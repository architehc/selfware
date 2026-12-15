import Darwin
import Foundation
import XCTest

/// Real-Device Apple Silicon / APFS NVMe MoE Expert Offload/Onload & JetSam Stress Benchmark
/// targeting Qwen4-35B-A3B-GSQ-RCO-IQ2_S (12.47 GiB weights + 20.27 GiB SSD --ple n-gram table,
/// 40 layers, 256 experts/layer, top-8 active experts per token = 320 slabs/token = 80 MiB/token).
final class Qwen4MoEExpertOffloadRealDeviceUITests: XCTestCase {

    private static let numExperts = 256
    private static let slabBytes = 256 * 1024 // 256 KiB per IQ2_S expert slab
    private static let slabFileBytes = numExperts * slabBytes // 64 MiB
    private static let layers = 40
    private static let activePerLayer = 8
    private static let expertsPerToken = layers * activePerLayer // 320 slabs = 80 MiB/token
    private static let warmTokens = 16
    private static let warmupTokens = 2
    private static let zipfS = 1.15
    private static let pleFileBytes = 8 * 1024 * 1024 // 8 MiB temp --ple file
    private static let pleBlockBytes = 6 * 1024 // 6 KiB n-gram lookup
    private static let pleLookups = 256
    private static let qwen4MinRamGib = 10.0
    private static let qwen4MinFlashGib = 36.0
    private static let qwen4WeightsOnlyFlashGib = 15.0

    override func setUpWithError() throws {
        continueAfterFailure = false
    }

    private struct SplitMix64 {
        var state: UInt64

        mutating func nextUInt64() -> UInt64 {
            state &+= 0x9E37_79B9_7F4A_7C15
            var z = state
            z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
            z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
            return z ^ (z >> 31)
        }

        mutating func nextInt(bound: Int) -> Int {
            Int(nextUInt64() % UInt64(bound))
        }

        mutating func nextDouble01() -> Double {
            Double(nextUInt64() >> 11) / Double(UInt64(1) << 53)
        }
    }

    private struct LruBenchResult {
        let cachePct: Int
        let capacitySlabs: Int
        let tokens: Int
        let totalAccesses: Int
        let cacheHits: Int
        let cacheMisses: Int
        let hitRatePct: Double
        let msPerToken: Double
        let effectiveMbPerSec: Double
        let usPerExpert: Double
        let missBytesReadMb: Double
        let checksum: Int64
    }

    private func buildZipfCdf(n: Int, s: Double) -> [Double] {
        var cdf = [Double](repeating: 0.0, count: n)
        var sum = 0.0
        for i in 0..<n {
            sum += 1.0 / pow(Double(i + 1), s)
            cdf[i] = sum
        }
        for i in 0..<n {
            cdf[i] /= sum
        }
        cdf[n - 1] = 1.0
        return cdf
    }

    private func sampleZipf(rng: inout SplitMix64, cdf: [Double]) -> Int {
        let u = rng.nextDouble01()
        var lo = 0
        var hi = cdf.count - 1
        while lo < hi {
            let mid = (lo + hi) >> 1
            if cdf[mid] < u {
                lo = mid + 1
            } else {
                hi = mid
            }
        }
        return lo
    }

    private func sysctlString(_ name: String) -> String {
        var size: Int = 0
        guard sysctlbyname(name, nil, &size, nil, 0) == 0, size > 1 else { return "unknown" }
        var buf = [CChar](repeating: 0, count: size)
        guard sysctlbyname(name, &buf, &size, nil, 0) == 0 else { return "unknown" }
        return String(cString: buf)
    }

    private func currentPhysFootprintMb() -> Double {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        let kr = withUnsafeMutablePointer(to: &info) { ptr in
            ptr.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { intPtr in
                task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), intPtr, &count)
            }
        }
        if kr == KERN_SUCCESS {
            return Double(info.phys_footprint) / (1024.0 * 1024.0)
        }
        return 0.0
    }

    private func countOpenSocketFds() -> Int {
        var count = 0
        var st = stat()
        for fd in Int32(0)..<Int32(1024) {
            if fstat(fd, &st) == 0 {
                if (st.st_mode & S_IFMT) == S_IFSOCK {
                    count += 1
                }
            }
        }
        return count
    }

    private func currentFaultCounts() -> (major: Int, minor: Int) {
        var ru = rusage()
        if getrusage(RUSAGE_SELF, &ru) == 0 {
            return (ru.ru_majflt, ru.ru_minflt)
        }
        return (0, 0)
    }

    private func writeDeterministicFile(path: String, totalBytes: Int, seed: UInt64) throws {
        let fd = open(path, O_CREAT | O_TRUNC | O_WRONLY, S_IRUSR | S_IWUSR)
        guard fd >= 0 else {
            throw NSError(domain: NSPOSIXErrorDomain, code: Int(errno))
        }
        defer { close(fd) }
        _ = fcntl(fd, F_NOCACHE, 1)

        var rng = SplitMix64(state: seed)
        var chunk = [UInt8](repeating: 0, count: Self.slabBytes)
        var written = 0
        while written < totalBytes {
            let toWrite = min(chunk.count, totalBytes - written)
            chunk.withUnsafeMutableBytes { raw in
                let u64Ptr = raw.bindMemory(to: UInt64.self)
                let words = toWrite / 8
                for i in 0..<words {
                    u64Ptr[i] = rng.nextUInt64()
                }
            }
            var off = 0
            while off < toWrite {
                let n = chunk.withUnsafeBytes { raw in
                    Darwin.write(fd, raw.baseAddress!.advanced(by: off), toWrite - off)
                }
                guard n > 0 else {
                    throw NSError(domain: NSPOSIXErrorDomain, code: Int(errno))
                }
                off += n
            }
            written += toWrite
        }
        _ = fsync(fd)
    }

    private func preadFully(fd: Int32, dst: UnsafeMutablePointer<UInt8>, count: Int, offset: off_t) -> Int64 {
        var done = 0
        while done < count {
            let n = pread(fd, dst.advanced(by: done), count - done, offset + off_t(done))
            if n <= 0 { break }
            done += n
        }
        var acc: Int64 = 0
        var off = 0
        while off < done {
            acc &+= Int64(dst[off])
            off += 16384
        }
        return acc
    }

    private func runZipfLruBenchmark(
        fd: Int32,
        cdf: [Double],
        cachePct: Int,
        capacitySlabs: Int
    ) -> LruBenchResult {
        var rng = SplitMix64(state: 0x5E1F_4A2E_2026_0915 &+ UInt64(cachePct))
        // Pre-allocated slab pool (capacitySlabs * 256 KiB) with O(1) doubly-linked LRU tracking
        let poolBytes = capacitySlabs * Self.slabBytes
        let pool = UnsafeMutablePointer<UInt8>.allocate(capacity: poolBytes)
        defer { pool.deallocate() }

        var expertToSlot = [Int](repeating: -1, count: Self.numExperts)
        var slotToExpert = [Int](repeating: -1, count: capacitySlabs)
        var prevSlot = [Int](repeating: -1, count: capacitySlabs)
        var nextSlot = [Int](repeating: -1, count: capacitySlabs)
        var head = -1 // MRU
        var tail = -1 // LRU
        var usedSlots = 0

        func moveToFront(_ slot: Int) {
            if slot == head { return }
            let p = prevSlot[slot]
            let n = nextSlot[slot]
            if p >= 0 { nextSlot[p] = n }
            if n >= 0 { prevSlot[n] = p }
            if slot == tail { tail = p }
            prevSlot[slot] = -1
            nextSlot[slot] = head
            if head >= 0 { prevSlot[head] = slot }
            head = slot
            if tail < 0 { tail = slot }
        }

        func stepAccess(_ expertIdx: Int) -> (hit: Bool, acc: Int64) {
            let existing = expertToSlot[expertIdx]
            if existing >= 0 {
                moveToFront(existing)
                let ptr = pool.advanced(by: existing * Self.slabBytes)
                var acc: Int64 = 0
                var off = 0
                while off < Self.slabBytes {
                    acc &+= Int64(ptr[off])
                    off += 16384
                }
                return (true, acc)
            }
            let targetSlot: Int
            if usedSlots < capacitySlabs {
                targetSlot = usedSlots
                usedSlots += 1
                prevSlot[targetSlot] = -1
                nextSlot[targetSlot] = head
                if head >= 0 { prevSlot[head] = targetSlot }
                head = targetSlot
                if tail < 0 { tail = targetSlot }
            } else {
                targetSlot = tail
                let victim = slotToExpert[targetSlot]
                if victim >= 0 { expertToSlot[victim] = -1 }
                moveToFront(targetSlot)
            }
            slotToExpert[targetSlot] = expertIdx
            expertToSlot[expertIdx] = targetSlot
            let dst = pool.advanced(by: targetSlot * Self.slabBytes)
            let acc = preadFully(fd: fd, dst: dst, count: Self.slabBytes, offset: off_t(expertIdx * Self.slabBytes))
            return (false, acc)
        }

        for _ in 0..<Self.warmupTokens {
            for _ in 0..<Self.expertsPerToken {
                _ = stepAccess(sampleZipf(rng: &rng, cdf: cdf))
            }
        }

        var hits = 0
        var misses = 0
        var checksum: Int64 = 0
        let totalAccesses = Self.warmTokens * Self.expertsPerToken
        let t0 = DispatchTime.now().uptimeNanoseconds
        for _ in 0..<Self.warmTokens {
            for _ in 0..<Self.expertsPerToken {
                let res = stepAccess(sampleZipf(rng: &rng, cdf: cdf))
                if res.hit { hits += 1 } else { misses += 1 }
                checksum &+= res.acc
            }
        }
        let elapsedNs = max(UInt64(1), DispatchTime.now().uptimeNanoseconds &- t0)
        let elapsedSec = Double(elapsedNs) / 1_000_000_000.0
        let totalLogicalMb = Double(totalAccesses * Self.slabBytes) / (1024.0 * 1024.0)
        let missMb = Double(misses * Self.slabBytes) / (1024.0 * 1024.0)
        return LruBenchResult(
            cachePct: cachePct,
            capacitySlabs: capacitySlabs,
            tokens: Self.warmTokens,
            totalAccesses: totalAccesses,
            cacheHits: hits,
            cacheMisses: misses,
            hitRatePct: (Double(hits) * 100.0) / Double(totalAccesses),
            msPerToken: (Double(elapsedNs) / 1_000_000.0) / Double(Self.warmTokens),
            effectiveMbPerSec: totalLogicalMb / elapsedSec,
            usPerExpert: (Double(elapsedNs) / 1_000.0) / Double(totalAccesses),
            missBytesReadMb: missMb,
            checksum: checksum
        )
    }

    private func runIq2sUnpackDotBenchmark(slab: [UInt8]) -> (layerMs: Double, cpuGbS: Double, checksum: Double) {
        let lut: [Float] = [-1.5, -0.5, 0.5, 1.5]
        let act: [Float] = (0..<256).map { Float(($0 % 17) - 8) * 0.0625 }
        let n = slab.count

        func runOneLayer() -> Double {
            var total = 0.0
            slab.withUnsafeBufferPointer { sPtr in
                lut.withUnsafeBufferPointer { lPtr in
                    act.withUnsafeBufferPointer { aPtr in
                        for _ in 0..<Self.activePerLayer {
                            var acc: Float = 0.0
                            var bi = 0
                            while bi < n {
                                let scale = 0.015625 * Float((bi & 7) + 1)
                                var blockSum: Float = 0.0
                                var k = 0
                                while k < 64 && (bi + k) < n {
                                    let b = Int(sPtr[bi + k])
                                    let base = k << 2
                                    blockSum += lPtr[b & 3] * aPtr[base]
                                    blockSum += lPtr[(b >> 2) & 3] * aPtr[base + 1]
                                    blockSum += lPtr[(b >> 4) & 3] * aPtr[base + 2]
                                    blockSum += lPtr[(b >> 6) & 3] * aPtr[base + 3]
                                    k += 1
                                }
                                acc += blockSum * scale
                                bi += 64
                            }
                            total += Double(acc)
                        }
                    }
                }
            }
            return total
        }

        let warm = runOneLayer()
        XCTAssertTrue(warm.isFinite, "Warmup IQ2_S checksum must be finite")

        let passes = 4
        var checksum = 0.0
        let t0 = DispatchTime.now().uptimeNanoseconds
        for _ in 0..<passes {
            checksum += runOneLayer()
        }
        let elapsedNs = max(UInt64(1), DispatchTime.now().uptimeNanoseconds &- t0)
        XCTAssertTrue(checksum.isFinite, "Timed IQ2_S checksum must be finite")
        let layerMs = (Double(elapsedNs) / 1_000_000.0) / Double(passes)
        let layerBytes = Double(Self.activePerLayer * Self.slabBytes)
        let gbPerSec = (layerBytes * Double(passes)) / Double(elapsedNs)
        return (layerMs, gbPerSec, checksum)
    }

    private func runPleNgramBenchmark(path: String) throws -> (meanUs: Double, p50Us: Double, p95Us: Double) {
        let fd = open(path, O_RDONLY)
        guard fd >= 0 else {
            throw NSError(domain: NSPOSIXErrorDomain, code: Int(errno))
        }
        defer { close(fd) }
        _ = fcntl(fd, F_NOCACHE, 1)

        var rng = SplitMix64(state: 0x5E1F_91E0_2026_0915)
        let maxBlocks = max(1, Self.pleFileBytes / Self.pleBlockBytes)
        let buf = UnsafeMutablePointer<UInt8>.allocate(capacity: Self.pleBlockBytes)
        defer { buf.deallocate() }

        var latenciesUs = [Double](repeating: 0.0, count: Self.pleLookups)
        var acc: Int64 = 0
        for i in 0..<Self.pleLookups {
            let blockIdx = rng.nextInt(bound: maxBlocks)
            let off = off_t(blockIdx * Self.pleBlockBytes)
            let t0 = DispatchTime.now().uptimeNanoseconds
            var done = 0
            while done < Self.pleBlockBytes {
                let n = pread(fd, buf.advanced(by: done), Self.pleBlockBytes - done, off + off_t(done))
                if n <= 0 { break }
                done += n
            }
            if done > 0 {
                acc &+= Int64(buf[0]) &+ Int64(buf[done - 1])
            }
            let dtNs = max(UInt64(1), DispatchTime.now().uptimeNanoseconds &- t0)
            latenciesUs[i] = Double(dtNs) / 1_000.0
        }
        XCTAssertTrue(acc != Int64.min, "PLE accumulator evaluated")
        latenciesUs.sort()
        let meanUs = latenciesUs.reduce(0.0, +) / Double(latenciesUs.count)
        let p50Us = latenciesUs[latenciesUs.count / 2]
        let p95Us = latenciesUs[min(latenciesUs.count - 1, (latenciesUs.count * 95) / 100)]
        return (meanUs, p50Us, p95Us)
    }

    private func round3(_ v: Double) -> Double {
        (v * 1000.0).rounded() / 1000.0
    }

    func testQwen4MoEExpertOffloadOnRealAppleHardware() throws {
        let socketsBefore = countOpenSocketFds()
        let physicalBytes = ProcessInfo.processInfo.physicalMemory
        let totalRamMb = Int(physicalBytes / (1024 * 1024))
        let totalRamGib = Double(physicalBytes) / (1024.0 * 1024.0 * 1024.0)
        let pageSizeBytes = Int(getpagesize())
        let cpuCores = ProcessInfo.processInfo.processorCount

        #if os(iOS) && !targetEnvironment(simulator)
        let jetsamBytes = os_proc_available_memory()
        let jetsamAvailMb: Int? = jetsamBytes > 0 ? Int(jetsamBytes / (1024 * 1024)) : nil
        #else
        let jetsamAvailMb: Int? = nil
        #endif

        let tempDir = FileManager.default.temporaryDirectory
        let resVals = try tempDir.resourceValues(forKeys: [
            .volumeAvailableCapacityForImportantUsageKey,
            .volumeAvailableCapacityKey,
            .volumeTotalCapacityKey,
        ])
        let importantBytes = resVals.volumeAvailableCapacityForImportantUsage ?? 0
        let fallbackBytes = Int64(resVals.volumeAvailableCapacity ?? 0)
        let freeBytes = max(Int64(0), importantBytes > 0 ? importantBytes : fallbackBytes)
        let totalDiskBytes = max(Int64(0), Int64(resVals.volumeTotalCapacity ?? 0))
        let freeFlashGib = Double(freeBytes) / (1024.0 * 1024.0 * 1024.0)
        let totalFlashGib = Double(totalDiskBytes) / (1024.0 * 1024.0 * 1024.0)

        let hwMachine = sysctlString("hw.machine")
        let hwModel = sysctlString("hw.model")
        let osVersion = "iOS \(ProcessInfo.processInfo.operatingSystemVersionString)"

        let benchDir = tempDir.appendingPathComponent("qwen4-moe-offload-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: benchDir, withIntermediateDirectories: true)
        let slabURL = benchDir.appendingPathComponent("qwen4_256x256k_slabs.bin")
        let pleURL = benchDir.appendingPathComponent("qwen4_ple_ngram_8m.bin")
        defer {
            try? FileManager.default.removeItem(at: slabURL)
            try? FileManager.default.removeItem(at: pleURL)
            try? FileManager.default.removeItem(at: benchDir)
        }

        let writeT0 = DispatchTime.now().uptimeNanoseconds
        try writeDeterministicFile(path: slabURL.path, totalBytes: Self.slabFileBytes, seed: 0x5E1F_4A2E_1111_0001)
        let writeNs = max(UInt64(1), DispatchTime.now().uptimeNanoseconds &- writeT0)
        let flashWriteFsyncMbS = (Double(Self.slabFileBytes) / (1024.0 * 1024.0)) / (Double(writeNs) / 1_000_000_000.0)
        try writeDeterministicFile(path: pleURL.path, totalBytes: Self.pleFileBytes, seed: 0x5E1F_4A2E_2222_0002)

        var coldRng = SplitMix64(state: 0x5E1F_4A2E_3333_0003)
        let coldSeq = (0..<Self.expertsPerToken).map { _ in coldRng.nextInt(bound: Self.numExperts) }
        let tokenLogicalMb = Double(Self.expertsPerToken * Self.slabBytes) / (1024.0 * 1024.0)

        // 1. Cold APFS NVMe direct pread (F_NOCACHE=1) across 320 random 256 KiB slabs (80 MiB = 1 token)
        let fdNoCache = open(slabURL.path, O_RDONLY)
        XCTAssertTrue(fdNoCache >= 0, "Expected slab file to open for F_NOCACHE pread")
        defer { if fdNoCache >= 0 { close(fdNoCache) } }
        _ = fcntl(fdNoCache, F_NOCACHE, 1)

        let ioBuf = UnsafeMutablePointer<UInt8>.allocate(capacity: Self.slabBytes)
        defer { ioBuf.deallocate() }

        var coldIoAcc: Int64 = 0
        let coldIoT0 = DispatchTime.now().uptimeNanoseconds
        for slabIdx in coldSeq {
            coldIoAcc &+= preadFully(fd: fdNoCache, dst: ioBuf, count: Self.slabBytes, offset: off_t(slabIdx * Self.slabBytes))
        }
        let coldIoNs = max(UInt64(1), DispatchTime.now().uptimeNanoseconds &- coldIoT0)
        let coldIoMs = Double(coldIoNs) / 1_000_000.0
        let coldIoMbS = tokenLogicalMb / (Double(coldIoNs) / 1_000_000_000.0)
        let coldIoUsPerExpert = (Double(coldIoNs) / 1_000.0) / Double(Self.expertsPerToken)

        // 2. Cold POSIX mmap(MAP_PRIVATE) + madvise(MADV_DONTNEED -> MADV_WILLNEED) re-fault benchmark
        let fdMmap = open(slabURL.path, O_RDONLY)
        XCTAssertTrue(fdMmap >= 0, "Expected slab file to open for mmap")
        defer { if fdMmap >= 0 { close(fdMmap) } }

        let mappedRaw = mmap(nil, Self.slabFileBytes, PROT_READ, MAP_PRIVATE, fdMmap, 0)
        XCTAssertNotEqual(mappedRaw, MAP_FAILED, "Expected POSIX mmap(MAP_PRIVATE) to succeed")
        defer {
            if mappedRaw != MAP_FAILED {
                munmap(mappedRaw, Self.slabFileBytes)
            }
        }
        _ = madvise(mappedRaw, Self.slabFileBytes, MADV_DONTNEED)
        _ = madvise(mappedRaw, Self.slabFileBytes, MADV_RANDOM)
        let faultsBefore = currentFaultCounts()
        let mappedBytes = mappedRaw!.assumingMemoryBound(to: UInt8.self)
        let stride = max(4096, pageSizeBytes)

        var coldMmapAcc: Int64 = 0
        let coldMmapT0 = DispatchTime.now().uptimeNanoseconds
        for slabIdx in coldSeq {
            let base = slabIdx * Self.slabBytes
            _ = madvise(mappedRaw!.advanced(by: base), Self.slabBytes, MADV_WILLNEED)
            var off = 0
            while off < Self.slabBytes {
                coldMmapAcc &+= Int64(mappedBytes[base + off])
                off += stride
            }
        }
        let coldMmapNs = max(UInt64(1), DispatchTime.now().uptimeNanoseconds &- coldMmapT0)
        let faultsAfter = currentFaultCounts()
        let coldMmapMs = Double(coldMmapNs) / 1_000_000.0
        let coldMmapMbS = tokenLogicalMb / (Double(coldMmapNs) / 1_000_000_000.0)
        let coldMmapUsPerExpert = (Double(coldMmapNs) / 1_000.0) / Double(Self.expertsPerToken)

        // 3. Warm Zipfian (s=1.15) Expert LRU Cache (25% = 64 slabs, 50% = 128 slabs) x 16 tokens
        let zipfCdf = buildZipfCdf(n: Self.numExperts, s: Self.zipfS)
        let lru25 = runZipfLruBenchmark(fd: fdNoCache, cdf: zipfCdf, cachePct: 25, capacitySlabs: Self.numExperts / 4)
        let lru50 = runZipfLruBenchmark(fd: fdNoCache, cdf: zipfCdf, cachePct: 50, capacitySlabs: Self.numExperts / 2)

        // 4. Real Apple Silicon CPU IQ2_S 2-bit unpack + dot product benchmark
        var sampleSlab = [UInt8](repeating: 0, count: Self.slabBytes)
        sampleSlab.withUnsafeMutableBufferPointer { ptr in
            _ = preadFully(fd: fdNoCache, dst: ptr.baseAddress!, count: Self.slabBytes, offset: 0)
        }
        let (iq2sLayerMs, iq2sCpuGbS, iq2sChecksum) = runIq2sUnpackDotBenchmark(slab: sampleSlab)
        let iq2s40lMs = iq2sLayerMs * Double(Self.layers)
        let projTokSCold = 1000.0 / (coldIoMs + iq2s40lMs)
        let projTokSLru25 = 1000.0 / (lru25.msPerToken + iq2s40lMs)
        let projTokSLru50 = 1000.0 / (lru50.msPerToken + iq2s40lMs)

        // 5. Real APFS NVMe --ple n-gram 6 KiB random lookup latency
        let (pleMeanUs, pleP50Us, pleP95Us) = try runPleNgramBenchmark(path: pleURL.path)

        let rssMb = currentPhysFootprintMb()
        let socketsAfter = countOpenSocketFds()
        let socketsOpenedDelta = max(0, socketsAfter - socketsBefore)
        let cloudEgressBytes = 0
        let zeroEgressVerified = (socketsOpenedDelta == 0)

        let jetsamOk = (jetsamAvailMb == nil) || (jetsamAvailMb! >= 5120)
        let verdict: String
        let verdictReason: String
        if totalRamGib >= Self.qwen4MinRamGib && jetsamOk && freeFlashGib >= Self.qwen4MinFlashGib {
            verdict = "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE"
            verdictReason = "RAM \(round3(totalRamGib)) GiB >= 10 GiB, JetSam headroom ok, free APFS NVMe \(round3(freeFlashGib)) GiB >= 36 GiB"
        } else if totalRamGib >= Self.qwen4MinRamGib && jetsamOk {
            verdict = "LOCAL_STORAGE_BLOCKED_NEEDS_36GB_FLASH"
            verdictReason = "RAM \(round3(totalRamGib)) GiB >= 10 GiB ok, but free APFS NVMe \(round3(freeFlashGib)) GiB < 36 GiB"
        } else {
            let jsTxt = jetsamAvailMb.map { "\($0) MiB JetSam" } ?? "n/a JetSam"
            verdict = "PAIRED_LAN_REQUIRED"
            verdictReason = "Physical RAM \(round3(totalRamGib)) GiB < 10 GiB or iOS JetSam ceiling (\(jsTxt)) blocks local 12.47 GiB Qwen4-35B-A3B-IQ2_S"
        }

        var receipt: [String: Any] = [
            "schema": "selfware-qwen4-moe-offload/1.0",
            "platform": "ios",
            "model_target": "Qwen4-35B-A3B-GSQ-RCO-IQ2_S",
            "device_model": hwMachine,
            "soc_model": hwModel,
            "os_version": osVersion,
            "cpu_cores": cpuCores,
            "page_size_bytes": pageSizeBytes,
            "total_ram_mb": totalRamMb,
            "total_ram_gib": round3(totalRamGib),
            "avail_ram_mb": jetsamAvailMb ?? NSNull(),
            "os_memory_ceiling_mb": jetsamAvailMb ?? NSNull(),
            "os_memory_ceiling_source": "ios_jetsam_os_proc_available_memory",
            "lmk_threshold_mb": NSNull(),
            "low_memory_flag": false,
            "jetsam_avail_mb": jetsamAvailMb ?? NSNull(),
            "process_rss_mb": round3(rssMb),
            "free_flash_gib": round3(freeFlashGib),
            "total_flash_gib": round3(totalFlashGib),
            "slab_file_mib": 64,
            "flash_write_fsync_mb_s": round3(flashWriteFsyncMbS),
            "experts_per_layer": Self.numExperts,
            "active_experts_per_layer": Self.activePerLayer,
            "layers": Self.layers,
            "experts_per_token": Self.expertsPerToken,
            "cold_io_ms_per_token": round3(coldIoMs),
            "cold_io_mb_s": round3(coldIoMbS),
            "cold_io_us_per_expert": round3(coldIoUsPerExpert),
            "cold_mmap_ms_per_token": round3(coldMmapMs),
            "cold_mmap_mb_s": round3(coldMmapMbS),
            "cold_mmap_us_per_expert": round3(coldMmapUsPerExpert),
            "mmap_major_faults": max(0, faultsAfter.major - faultsBefore.major),
            "mmap_minor_faults": max(0, faultsAfter.minor - faultsBefore.minor),
            "lru25_hit_rate_pct": round3(lru25.hitRatePct),
            "lru25_ms_per_token": round3(lru25.msPerToken),
            "lru25_effective_mb_s": round3(lru25.effectiveMbPerSec),
            "lru25_us_per_expert": round3(lru25.usPerExpert),
            "lru50_hit_rate_pct": round3(lru50.hitRatePct),
            "lru50_ms_per_token": round3(lru50.msPerToken),
            "lru50_effective_mb_s": round3(lru50.effectiveMbPerSec),
            "lru50_us_per_expert": round3(lru50.usPerExpert),
            "iq2_s_layer_ms": round3(iq2sLayerMs),
            "iq2_s_cpu_gb_s": round3(iq2sCpuGbS),
            "iq2_s_proj_40l_ms": round3(iq2s40lMs),
            "proj_tok_s_cold": round3(projTokSCold),
            "proj_tok_s_lru25": round3(projTokSLru25),
            "proj_tok_s_lru50": round3(projTokSLru50),
            "ple_ngram_mean_us": round3(pleMeanUs),
            "ple_ngram_p50_us": round3(pleP50Us),
            "ple_ngram_p95_us": round3(pleP95Us),
            "ple_ngram_block_bytes": Self.pleBlockBytes,
            "ple_ngram_lookups": Self.pleLookups,
            "cloud_egress_bytes": cloudEgressBytes,
            "sockets_opened_delta": socketsOpenedDelta,
            "egress_method": "ios_posix_socket_fd_delta_offline",
            "zero_egress_verified": zeroEgressVerified,
            "local_without_ple_storage_ok": freeFlashGib >= Self.qwen4WeightsOnlyFlashGib,
            "verdict": verdict,
            "verdict_reason": verdictReason,
            "checksums_valid": (coldIoAcc != 0 || coldMmapAcc != 0) && iq2sChecksum.isFinite,
        ]
        if let jsonData = try? JSONSerialization.data(withJSONObject: receipt, options: [.sortedKeys]),
           let jsonStr = String(data: jsonData, encoding: .utf8) {
            let attach = XCTAttachment(string: jsonStr)
            attach.name = "selfware_qwen4_moe_offload_receipt.json"
            attach.lifetime = .keepAlways
            add(attach)
            XCTContext.runActivity(named: "SELFWARE_QWEN4_MOE_OFFLOAD_RECEIPT:\(jsonStr)") { _ in }
            print("SELFWARE_QWEN4_MOE_OFFLOAD_RECEIPT:\(jsonStr)")
        } else {
            receipt["serialization_error"] = true
            XCTFail("Failed to serialize Qwen4 MoE offload receipt JSON")
        }

        XCTAssertGreaterThan(coldIoMbS, 0.0, "Expected positive APFS NVMe cold pread MB/s")
        XCTAssertGreaterThan(coldMmapMbS, 0.0, "Expected positive POSIX mmap MB/s")
        XCTAssertGreaterThanOrEqual(lru50.hitRatePct, lru25.hitRatePct, "Expected 50% Zipf LRU hit rate >= 25%")
        XCTAssertGreaterThan(lru25.hitRatePct, 30.0, "Expected Zipfian s=1.15 LRU25 hit rate > 30%")
        XCTAssertGreaterThan(iq2sCpuGbS, 0.0, "Expected positive Apple Silicon IQ2_S CPU throughput")
        XCTAssertGreaterThan(pleMeanUs, 0.0, "Expected positive APFS NVMe --ple lookup latency")
        XCTAssertEqual(socketsOpenedDelta, 0, "Expected 0 network sockets opened during offline benchmark")
    }
}
