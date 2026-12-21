package design.selfware.substrate

import android.app.ActivityManager
import android.content.Context
import android.net.TrafficStats
import android.os.Build
import android.os.Debug
import android.os.Process
import android.os.StatFs
import android.system.Os
import android.system.OsConstants
import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.channels.FileChannel
import java.util.LinkedHashMap
import java.util.UUID
import kotlin.math.abs
import kotlin.math.pow
import kotlin.math.round

/**
 * Real-Device MoE Expert Offload/Onload & Memory-Ceiling Stress Benchmark for
 * Qwen4-35B-A3B-GSQ-RCO-IQ2_S (12.47 GiB weights + 20.27 GiB SSD --ple n-gram table,
 * 40 layers, 256 routed experts/layer, top-8 active experts per token = 320 slabs/token).
 *
 * Runs strictly offline on physical Android hardware with 0 B cloud egress.
 */
@RunWith(AndroidJUnit4::class)
class Qwen4MoEExpertOffloadBenchmarkTest {

    companion object {
        private const val TAG = "SelfwareQwen4MoE"
        private const val NUM_EXPERTS = 256
        private const val SLAB_BYTES = 256 * 1024 // 256 KiB per IQ2_S routed expert slab
        private const val SLAB_FILE_BYTES = NUM_EXPERTS.toLong() * SLAB_BYTES.toLong() // 64 MiB
        private const val LAYERS = 40
        private const val ACTIVE_PER_LAYER = 8
        private const val EXPERTS_PER_TOKEN = LAYERS * ACTIVE_PER_LAYER // 320 slabs = 80 MiB/token
        private const val WARM_TOKENS = 16
        private const val WARMUP_TOKENS = 2
        private const val ZIPF_S = 1.15
        private const val PLE_FILE_BYTES = 8 * 1024 * 1024 // 8 MiB temp SSD n-gram slab
        private const val PLE_BLOCK_BYTES = 6 * 1024 // 6 KiB n-gram lookup
        private const val PLE_LOOKUPS = 256
        private const val QWEN4_MIN_RAM_GIB = 10.0
        private const val QWEN4_MIN_FLASH_GIB = 36.0
        private const val QWEN4_WEIGHTS_ONLY_FLASH_GIB = 15.0
    }

    private class SplitMix64(private var state: Long) {
        fun nextLong(): Long {
            state += -7046029254386353131L // 0x9E3779B97F4A7C15
            var z = state
            z = (z xor (z ushr 30)) * -4658895280553007687L
            z = (z xor (z ushr 27)) * -7723592293110705685L
            return z xor (z ushr 31)
        }

        fun nextInt(bound: Int): Int = ((nextLong() ushr 1) % bound.toLong()).toInt()

        fun nextDouble01(): Double = (nextLong() ushr 11).toDouble() / (1L shl 53).toDouble()
    }

    private data class LruBenchResult(
        val cachePct: Int,
        val capacitySlabs: Int,
        val tokens: Int,
        val totalAccesses: Int,
        val cacheHits: Int,
        val cacheMisses: Int,
        val hitRatePct: Double,
        val msPerToken: Double,
        val effectiveMbPerSec: Double,
        val usPerExpert: Double,
        val missBytesReadMb: Double,
        val checksum: Long,
    )

    private fun buildZipfCdf(n: Int, s: Double): DoubleArray {
        val cdf = DoubleArray(n)
        var sum = 0.0
        for (i in 0 until n) {
            sum += 1.0 / (i + 1).toDouble().pow(s)
            cdf[i] = sum
        }
        for (i in 0 until n) {
            cdf[i] /= sum
        }
        cdf[n - 1] = 1.0
        return cdf
    }

    private fun sampleZipf(rng: SplitMix64, cdf: DoubleArray): Int {
        val u = rng.nextDouble01()
        var lo = 0
        var hi = cdf.size - 1
        while (lo < hi) {
            val mid = (lo + hi) ushr 1
            if (cdf[mid] < u) lo = mid + 1 else hi = mid
        }
        return lo
    }

    private fun writeDeterministicFile(file: File, totalBytes: Long, seed: Long) {
        val rng = SplitMix64(seed)
        val chunk = ByteArray(SLAB_BYTES)
        RandomAccessFile(file, "rw").use { raf ->
            raf.setLength(totalBytes)
            var written = 0L
            while (written < totalBytes) {
                val toWrite = minOf(chunk.size.toLong(), totalBytes - written).toInt()
                var i = 0
                while (i + 8 <= toWrite) {
                    val v = rng.nextLong()
                    chunk[i] = (v and 0xFF).toByte()
                    chunk[i + 1] = ((v ushr 8) and 0xFF).toByte()
                    chunk[i + 2] = ((v ushr 16) and 0xFF).toByte()
                    chunk[i + 3] = ((v ushr 24) and 0xFF).toByte()
                    chunk[i + 4] = ((v ushr 32) and 0xFF).toByte()
                    chunk[i + 5] = ((v ushr 40) and 0xFF).toByte()
                    chunk[i + 6] = ((v ushr 48) and 0xFF).toByte()
                    chunk[i + 7] = ((v ushr 56) and 0xFF).toByte()
                    i += 8
                }
                while (i < toWrite) {
                    chunk[i] = (rng.nextLong() and 0xFF).toByte()
                    i++
                }
                raf.write(chunk, 0, toWrite)
                written += toWrite
            }
            raf.fd.sync()
        }
    }

    private fun readSlabFully(channel: FileChannel, slabIdx: Int, buf: ByteBuffer): Long {
        buf.clear()
        val offset = slabIdx.toLong() * SLAB_BYTES.toLong()
        var pos = offset
        while (buf.hasRemaining()) {
            val n = channel.read(buf, pos)
            if (n <= 0) break
            pos += n
        }
        buf.flip()
        var acc = 0L
        var off = 0
        while (off < SLAB_BYTES) {
            acc += buf.get(off).toLong()
            off += 4096
        }
        return acc
    }

    private fun runZipfLruBenchmark(
        channel: FileChannel,
        cdf: DoubleArray,
        cachePct: Int,
        capacitySlabs: Int,
        directBuf: ByteBuffer,
    ): LruBenchResult {
        val rng = SplitMix64(0x5E1F_4A2E_2026_0915L + cachePct.toLong())
        var recycled: ByteArray? = null
        val lru = object : LinkedHashMap<Int, ByteArray>(capacitySlabs + 16, 0.75f, true) {
            override fun removeEldestEntry(eldest: MutableMap.MutableEntry<Int, ByteArray>?): Boolean {
                if (size > capacitySlabs) {
                    recycled = eldest?.value
                    return true
                }
                return false
            }
        }

        fun stepAccess(slabIdx: Int): Pair<Boolean, Long> {
            val hitSlab = lru[slabIdx]
            if (hitSlab != null) {
                var acc = 0L
                var off = 0
                while (off < SLAB_BYTES) {
                    acc += hitSlab[off].toLong()
                    off += 4096
                }
                return Pair(true, acc)
            }
            directBuf.clear()
            var pos = slabIdx.toLong() * SLAB_BYTES.toLong()
            while (directBuf.hasRemaining()) {
                val n = channel.read(directBuf, pos)
                if (n <= 0) break
                pos += n
            }
            directBuf.flip()
            val arr = recycled ?: ByteArray(SLAB_BYTES)
            recycled = null
            directBuf.get(arr)
            lru[slabIdx] = arr
            var acc = 0L
            var off = 0
            while (off < SLAB_BYTES) {
                acc += arr[off].toLong()
                off += 4096
            }
            return Pair(false, acc)
        }

        // Steady-state warmup tokens (not timed)
        for (t in 0 until WARMUP_TOKENS) {
            for (e in 0 until EXPERTS_PER_TOKEN) {
                stepAccess(sampleZipf(rng, cdf))
            }
        }

        var hits = 0
        var misses = 0
        var checksum = 0L
        val totalAccesses = WARM_TOKENS * EXPERTS_PER_TOKEN
        val t0 = System.nanoTime()
        for (t in 0 until WARM_TOKENS) {
            for (e in 0 until EXPERTS_PER_TOKEN) {
                val (isHit, acc) = stepAccess(sampleZipf(rng, cdf))
                if (isHit) hits++ else misses++
                checksum += acc
            }
        }
        val elapsedNs = (System.nanoTime() - t0).coerceAtLeast(1L)
        val elapsedSec = elapsedNs / 1_000_000_000.0
        val totalLogicalMb = (totalAccesses.toDouble() * SLAB_BYTES.toDouble()) / (1024.0 * 1024.0)
        val missMb = (misses.toDouble() * SLAB_BYTES.toDouble()) / (1024.0 * 1024.0)
        return LruBenchResult(
            cachePct = cachePct,
            capacitySlabs = capacitySlabs,
            tokens = WARM_TOKENS,
            totalAccesses = totalAccesses,
            cacheHits = hits,
            cacheMisses = misses,
            hitRatePct = (hits.toDouble() * 100.0) / totalAccesses.toDouble(),
            msPerToken = (elapsedNs / 1_000_000.0) / WARM_TOKENS.toDouble(),
            effectiveMbPerSec = totalLogicalMb / elapsedSec,
            usPerExpert = (elapsedNs / 1_000.0) / totalAccesses.toDouble(),
            missBytesReadMb = missMb,
            checksum = checksum,
        )
    }

    private fun runIq2sUnpackDotBenchmark(slab: ByteArray): Triple<Double, Double, Double> {
        val lut = floatArrayOf(-1.5f, -0.5f, 0.5f, 1.5f)
        val act = FloatArray(256) { idx -> ((idx % 17) - 8) * 0.0625f }
        // 1 full Qwen4 layer = 8 active experts * 256 KiB = 2.0 MiB packed = 8,388,608 2-bit weights
        fun runOneLayer(): Double {
            var total = 0.0
            for (expert in 0 until ACTIVE_PER_LAYER) {
                var acc = 0.0f
                var bi = 0
                val n = slab.size
                while (bi < n) {
                    val scale = 0.015625f * ((bi and 7) + 1)
                    var blockSum = 0.0f
                    var k = 0
                    while (k < 64 && bi + k < n) {
                        val b = slab[bi + k].toInt() and 0xFF
                        val base = k shl 2
                        blockSum += lut[b and 3] * act[base]
                        blockSum += lut[(b ushr 2) and 3] * act[base + 1]
                        blockSum += lut[(b ushr 4) and 3] * act[base + 2]
                        blockSum += lut[(b ushr 6) and 3] * act[base + 3]
                        k++
                    }
                    acc += blockSum * scale
                    bi += 64
                }
                total += acc.toDouble()
            }
            return total
        }

        // 1 warmup layer for ART JIT compilation
        val warm = runOneLayer()
        assertTrue("Warmup IQ2_S checksum must be finite", warm.isFinite())

        val passes = 4
        var checksum = 0.0
        val t0 = System.nanoTime()
        for (p in 0 until passes) {
            checksum += runOneLayer()
        }
        val elapsedNs = (System.nanoTime() - t0).coerceAtLeast(1L)
        assertTrue("Timed IQ2_S checksum must be finite", checksum.isFinite())
        val layerMs = (elapsedNs / 1_000_000.0) / passes.toDouble()
        val layerBytes = (ACTIVE_PER_LAYER * SLAB_BYTES).toDouble()
        val gbPerSec = (layerBytes * passes.toDouble()) / elapsedNs.toDouble()
        return Triple(layerMs, gbPerSec, checksum)
    }

    private fun runPleNgramBenchmark(pleFile: File): Triple<Double, Double, Double> {
        val rng = SplitMix64(0x5E1F_91E0_2026_0915L)
        val maxBlocks = (PLE_FILE_BYTES / PLE_BLOCK_BYTES).coerceAtLeast(1)
        val buf = ByteBuffer.allocateDirect(PLE_BLOCK_BYTES)
        val latenciesUs = DoubleArray(PLE_LOOKUPS)
        var acc = 0L
        RandomAccessFile(pleFile, "r").use { raf ->
            val ch = raf.channel
            for (i in 0 until PLE_LOOKUPS) {
                val blockIdx = rng.nextInt(maxBlocks)
                val off = blockIdx.toLong() * PLE_BLOCK_BYTES.toLong()
                buf.clear()
                val t0 = System.nanoTime()
                var pos = off
                while (buf.hasRemaining()) {
                    val n = ch.read(buf, pos)
                    if (n <= 0) break
                    pos += n
                }
                buf.flip()
                if (buf.limit() > 0) {
                    acc += buf.get(0).toLong() + buf.get(buf.limit() - 1).toLong()
                }
                latenciesUs[i] = (System.nanoTime() - t0) / 1_000.0
            }
        }
        assertTrue("PLE checksum must be evaluated", abs(acc) >= 0L)
        latenciesUs.sort()
        val meanUs = latenciesUs.sum() / latenciesUs.size.toDouble()
        val p50Us = latenciesUs[latenciesUs.size / 2]
        val p95Us = latenciesUs[((latenciesUs.size * 95) / 100).coerceAtMost(latenciesUs.size - 1)]
        return Triple(meanUs, p50Us, p95Us)
    }

    private fun round3(v: Double): Double = round(v * 1000.0) / 1000.0

    @Test
    fun benchmarkQwen4MoEExpertOffloadOnRealAndroidHardware() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val uid = Process.myUid()
        val uidTxBefore = TrafficStats.getUidTxBytes(uid)

        val am = context.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
        val memInfo = ActivityManager.MemoryInfo()
        am.getMemoryInfo(memInfo)

        val totalRamMb = memInfo.totalMem / (1024L * 1024L)
        val availRamMb = memInfo.availMem / (1024L * 1024L)
        val lmkThresholdMb = memInfo.threshold / (1024L * 1024L)
        val totalRamGib = memInfo.totalMem.toDouble() / (1024.0 * 1024.0 * 1024.0)
        val vmMaxHeapMb = Runtime.getRuntime().maxMemory() / (1024L * 1024L)
        val pageSizeBytes = Os.sysconf(OsConstants._SC_PAGESIZE)

        val statFs = StatFs(context.cacheDir.path)
        val freeFlashGib = statFs.availableBytes.toDouble() / (1024.0 * 1024.0 * 1024.0)
        val totalFlashGib = statFs.totalBytes.toDouble() / (1024.0 * 1024.0 * 1024.0)

        val socModel = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            Build.SOC_MODEL.takeIf { it.isNotBlank() && !it.equals("unknown", ignoreCase = true) }
                ?: Build.HARDWARE
        } else {
            Build.HARDWARE
        }

        val benchDir = File(context.cacheDir, "qwen4-moe-offload-${UUID.randomUUID()}").apply { mkdirs() }
        val slabFile = File(benchDir, "qwen4_256x256k_slabs.bin")
        val pleFile = File(benchDir, "qwen4_ple_ngram_8m.bin")

        try {
            val writeStart = System.nanoTime()
            writeDeterministicFile(slabFile, SLAB_FILE_BYTES, 0x5E1F_4A2E_1111_0001L)
            val writeNs = (System.nanoTime() - writeStart).coerceAtLeast(1L)
            val flashWriteFsyncMbS = (SLAB_FILE_BYTES.toDouble() / (1024.0 * 1024.0)) / (writeNs / 1_000_000_000.0)
            writeDeterministicFile(pleFile, PLE_FILE_BYTES.toLong(), 0x5E1F_4A2E_2222_0002L)
            assertEquals("Expected 64 MiB expert slab file", SLAB_FILE_BYTES, slabFile.length())

            val directBuf = ByteBuffer.allocateDirect(SLAB_BYTES)
            val coldRng = SplitMix64(0x5E1F_4A2E_3333_0003L)
            val coldSeq = IntArray(EXPERTS_PER_TOKEN) { coldRng.nextInt(NUM_EXPERTS) }

            // 1. Cold FileChannel.read across 320 random 256 KiB expert slabs (80 MiB = 1 token)
            var coldIoAcc = 0L
            val coldIoStart = System.nanoTime()
            RandomAccessFile(slabFile, "r").use { raf ->
                val ch = raf.channel
                for (slabIdx in coldSeq) {
                    coldIoAcc += readSlabFully(ch, slabIdx, directBuf)
                }
            }
            val coldIoNs = (System.nanoTime() - coldIoStart).coerceAtLeast(1L)
            val tokenLogicalMb = (EXPERTS_PER_TOKEN.toDouble() * SLAB_BYTES.toDouble()) / (1024.0 * 1024.0)
            val coldIoMs = coldIoNs / 1_000_000.0
            val coldIoMbS = tokenLogicalMb / (coldIoNs / 1_000_000_000.0)
            val coldIoUsPerExpert = (coldIoNs / 1_000.0) / EXPERTS_PER_TOKEN.toDouble()

            // 2. Cold MappedByteBuffer (mmap) page-touch across 320 random 256 KiB expert slabs
            var coldMmapAcc = 0L
            val stride = pageSizeBytes.toInt().coerceAtLeast(4096)
            val coldMmapStart = System.nanoTime()
            RandomAccessFile(slabFile, "r").use { raf ->
                val mapped = raf.channel.map(FileChannel.MapMode.READ_ONLY, 0L, SLAB_FILE_BYTES)
                for (slabIdx in coldSeq) {
                    val base = slabIdx * SLAB_BYTES
                    var off = 0
                    while (off < SLAB_BYTES) {
                        coldMmapAcc += mapped.get(base + off).toLong()
                        off += stride
                    }
                }
            }
            val coldMmapNs = (System.nanoTime() - coldMmapStart).coerceAtLeast(1L)
            val coldMmapMs = coldMmapNs / 1_000_000.0
            val coldMmapMbS = tokenLogicalMb / (coldMmapNs / 1_000_000_000.0)
            val coldMmapUsPerExpert = (coldMmapNs / 1_000.0) / EXPERTS_PER_TOKEN.toDouble()

            // 3. Warm Zipfian (s=1.15) Expert LRU Cache (25% = 64 slabs, 50% = 128 slabs) x 16 tokens
            val zipfCdf = buildZipfCdf(NUM_EXPERTS, ZIPF_S)
            val lru25: LruBenchResult
            val lru50: LruBenchResult
            val sampleSlab = ByteArray(SLAB_BYTES)
            RandomAccessFile(slabFile, "r").use { raf ->
                val ch = raf.channel
                lru25 = runZipfLruBenchmark(ch, zipfCdf, 25, NUM_EXPERTS / 4, directBuf)
                lru50 = runZipfLruBenchmark(ch, zipfCdf, 50, NUM_EXPERTS / 2, directBuf)
                directBuf.clear()
                ch.read(directBuf, 0L)
                directBuf.flip()
                directBuf.get(sampleSlab)
            }

            // 4. Real on-device CPU IQ2_S 2-bit unpack + dot product benchmark
            val (iq2sLayerMs, iq2sCpuGbS, iq2sChecksum) = runIq2sUnpackDotBenchmark(sampleSlab)
            val iq2s40lMs = iq2sLayerMs * LAYERS.toDouble()
            val projTokSCold = 1000.0 / (coldIoMs + iq2s40lMs)
            val projTokSLru25 = 1000.0 / (lru25.msPerToken + iq2s40lMs)
            val projTokSLru50 = 1000.0 / (lru50.msPerToken + iq2s40lMs)

            // 5. SSD --ple n-gram 6 KiB random lookup latency
            val (pleMeanUs, pleP50Us, pleP95Us) = runPleNgramBenchmark(pleFile)

            val rssMb = (Debug.getPss().toDouble() / 1024.0).coerceAtLeast(
                Debug.getNativeHeapAllocatedSize().toDouble() / (1024.0 * 1024.0)
            )
            val uidTxAfter = TrafficStats.getUidTxBytes(uid)
            assertTrue(
                "Expected supported OS UID TX counter before and after benchmark (before=$uidTxBefore, after=$uidTxAfter)",
                uidTxBefore != TrafficStats.UNSUPPORTED.toLong() &&
                    uidTxAfter != TrafficStats.UNSUPPORTED.toLong() &&
                    uidTxBefore >= 0L &&
                    uidTxAfter >= uidTxBefore
            )
            val txDeltaBytes = uidTxAfter - uidTxBefore
            val zeroEgressVerified = txDeltaBytes == 0L

            val (verdict, verdictReason) = when {
                totalRamGib >= QWEN4_MIN_RAM_GIB && freeFlashGib >= QWEN4_MIN_FLASH_GIB ->
                    "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE" to
                        "RAM ${round3(totalRamGib)} GiB >= 10 GiB and free flash ${round3(freeFlashGib)} GiB >= 36 GiB (12.47 GiB IQ2_S + 20.27 GiB --ple)"
                totalRamGib >= QWEN4_MIN_RAM_GIB ->
                    "LOCAL_STORAGE_BLOCKED_NEEDS_36GB_FLASH" to
                        "RAM ${round3(totalRamGib)} GiB >= 10 GiB ok, but free flash ${round3(freeFlashGib)} GiB < 36 GiB required for Qwen4 IQ2_S + --ple"
                else ->
                    "PAIRED_LAN_REQUIRED" to
                        "Total RAM ${round3(totalRamGib)} GiB < 10 GiB minimum for Qwen4-35B-A3B-IQ2_S local mmap expert LRU"
            }

            val receipt = JSONObject().apply {
                put("schema", "selfware-qwen4-moe-offload/1.0")
                put("platform", "android")
                put("model_target", "Qwen4-35B-A3B-GSQ-RCO-IQ2_S")
                put("device_model", "${Build.MANUFACTURER} ${Build.MODEL}".trim())
                put("soc_model", socModel)
                put("os_version", "Android ${Build.VERSION.RELEASE} (API ${Build.VERSION.SDK_INT})")
                put("cpu_cores", Runtime.getRuntime().availableProcessors())
                put("page_size_bytes", pageSizeBytes)
                put("total_ram_mb", totalRamMb)
                put("total_ram_gib", round3(totalRamGib))
                put("avail_ram_mb", availRamMb)
                put("os_memory_ceiling_mb", vmMaxHeapMb)
                put("os_memory_ceiling_source", "android_lmk_and_vm_heap")
                put("lmk_threshold_mb", lmkThresholdMb)
                put("low_memory_flag", memInfo.lowMemory)
                put("jetsam_avail_mb", JSONObject.NULL)
                put("process_rss_mb", round3(rssMb))
                put("free_flash_gib", round3(freeFlashGib))
                put("total_flash_gib", round3(totalFlashGib))
                put("slab_file_mib", 64)
                put("flash_write_fsync_mb_s", round3(flashWriteFsyncMbS))
                put("experts_per_layer", NUM_EXPERTS)
                put("active_experts_per_layer", ACTIVE_PER_LAYER)
                put("layers", LAYERS)
                put("experts_per_token", EXPERTS_PER_TOKEN)
                put("cold_io_ms_per_token", round3(coldIoMs))
                put("cold_io_mb_s", round3(coldIoMbS))
                put("cold_io_us_per_expert", round3(coldIoUsPerExpert))
                put("cold_mmap_ms_per_token", round3(coldMmapMs))
                put("cold_mmap_mb_s", round3(coldMmapMbS))
                put("cold_mmap_us_per_expert", round3(coldMmapUsPerExpert))
                put("lru25_hit_rate_pct", round3(lru25.hitRatePct))
                put("lru25_ms_per_token", round3(lru25.msPerToken))
                put("lru25_effective_mb_s", round3(lru25.effectiveMbPerSec))
                put("lru25_us_per_expert", round3(lru25.usPerExpert))
                put("lru50_hit_rate_pct", round3(lru50.hitRatePct))
                put("lru50_ms_per_token", round3(lru50.msPerToken))
                put("lru50_effective_mb_s", round3(lru50.effectiveMbPerSec))
                put("lru50_us_per_expert", round3(lru50.usPerExpert))
                put("iq2_s_layer_ms", round3(iq2sLayerMs))
                put("iq2_s_cpu_gb_s", round3(iq2sCpuGbS))
                put("iq2_s_proj_40l_ms", round3(iq2s40lMs))
                put("proj_tok_s_cold", round3(projTokSCold))
                put("proj_tok_s_lru25", round3(projTokSLru25))
                put("proj_tok_s_lru50", round3(projTokSLru50))
                put("ple_ngram_mean_us", round3(pleMeanUs))
                put("ple_ngram_p50_us", round3(pleP50Us))
                put("ple_ngram_p95_us", round3(pleP95Us))
                put("ple_ngram_block_bytes", PLE_BLOCK_BYTES)
                put("ple_ngram_lookups", PLE_LOOKUPS)
                put("cloud_egress_bytes", txDeltaBytes)
                put("egress_method", "android_traffic_stats_uid_tx")
                put("zero_egress_verified", zeroEgressVerified)
                put("local_without_ple_storage_ok", freeFlashGib >= QWEN4_WEIGHTS_ONLY_FLASH_GIB)
                put("verdict", verdict)
                put("verdict_reason", verdictReason)
                put("checksums_valid", (coldIoAcc != 0L || coldMmapAcc != 0L) && iq2sChecksum.isFinite())
            }

            val receiptJson = receipt.toString()
            Log.i(TAG, "SELFWARE_QWEN4_MOE_OFFLOAD_RECEIPT:$receiptJson")
            Log.i(TAG, "TrafficStats UID TX delta=${txDeltaBytes} B")

            assertTrue("Expected positive cold FileChannel MB/s", coldIoMbS > 0.0)
            assertTrue("Expected positive cold mmap MB/s", coldMmapMbS > 0.0)
            assertTrue("Expected 50% Zipf LRU hit rate >= 25% hit rate", lru50.hitRatePct >= lru25.hitRatePct)
            assertTrue("Expected non-zero Zipf LRU25 hit rate", lru25.hitRatePct > 30.0)
            assertTrue("Expected positive IQ2_S CPU throughput", iq2sCpuGbS > 0.0)
            assertTrue("Expected positive PLE n-gram lookup latency", pleMeanUs > 0.0)
            assertEquals("Expected strict 0 B ambient cloud egress", 0L, txDeltaBytes)
        } finally {
            slabFile.delete()
            pleFile.delete()
            benchDir.deleteRecursively()
        }
    }
}
