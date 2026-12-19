import AVFoundation
import CoreML
import Darwin
import Foundation
import LocalAuthentication
import Metal
import SelfwareCoreBridge
import Speech
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif
#if canImport(CoreMotion) && os(iOS)
import CoreMotion
#endif
#if canImport(CoreHaptics) && os(iOS)
import CoreHaptics
#endif
#if canImport(CoreNFC) && os(iOS)
import CoreNFC
#endif

/// Live on-device hardware, Apple Silicon, Metal/CoreML/ANE, dynamic framework (`dlopen`),
/// HAL peripheral, Rust C-ABI engine, and endpoint reachability probe view.
///
/// Activated by `--selfware-device-probe` launch argument for real-device fleet telemetry.
public struct DeviceLibraryAndEndpointProbeView: View {
    @State private var isRunning: Bool = true
    @State private var summaryLines: [(String, String)] = []
    @State private var fullJsonPayload: String = ""
    @State private var deviceTitle: String = "Probing hardware..."

    public init() {}

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 12) {
                    SelfwareBrandMarkView(size: 42)
                        .accessibilityIdentifier("probe_brand_logo")
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Selfware Device Probe")
                            .font(.headline.weight(.bold))
                        Text(deviceTitle)
                            .font(.caption.monospaced())
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                    Text(isRunning ? "PROBING" : "DONE")
                        .font(.caption2.monospaced().weight(.bold))
                        .padding(.horizontal, 8)
                        .padding(.vertical, 4)
                        .background(isRunning ? Color.orange.opacity(0.16) : Color.green.opacity(0.16))
                        .foregroundStyle(isRunning ? Color.orange : Color.green)
                        .clipShape(Capsule())
                        .accessibilityIdentifier(isRunning ? "probe_status_running" : "probe_status_done")
                }
                .padding(14)
                .background(Color(red: 0.96, green: 0.97, blue: 0.98))
                .clipShape(RoundedRectangle(cornerRadius: 12))

                ForEach(Array(summaryLines.enumerated()), id: \.offset) { _, pair in
                    HStack(alignment: .top) {
                        Text(pair.0)
                            .font(.caption.monospaced().weight(.semibold))
                            .foregroundStyle(.secondary)
                            .frame(width: 132, alignment: .leading)
                        Text(pair.1)
                            .font(.caption.monospaced())
                            .foregroundStyle(.primary)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .padding(.vertical, 4)
                    Divider()
                }

                // Expose full JSON payload in a hidden-height Text element so XCUITest can retrieve it deterministically
                if !fullJsonPayload.isEmpty {
                    Text(fullJsonPayload)
                        .font(.system(size: 1))
                        .opacity(0.02)
                        .frame(maxWidth: .infinity, maxHeight: 4)
                        .accessibilityIdentifier("probe_json_payload")
                        .accessibilityLabel(fullJsonPayload)
                }
            }
            .padding(16)
        }
        .background(Color.white.ignoresSafeArea())
        .task {
            await executeProbe()
        }
    }

    private func executeProbe() async {
        let result = await Task.detached(priority: .userInitiated) {
            Self.collectFullProbePayload()
        }.value

        await MainActor.run {
            self.deviceTitle = result.title
            self.summaryLines = result.summary
            self.fullJsonPayload = result.json
            self.isRunning = false
        }

        // Emit lossless chunked JSON into device syslog as well
        let chunkSize = 1100
        let chars = Array(result.json)
        let total = max(1, (chars.count + chunkSize - 1) / chunkSize)
        NSLog("SELFWARE_DEVICE_PROBE_BEGIN:chunks=%d:bytes=%d", total, chars.count)
        for idx in 0..<total {
            let start = idx * chunkSize
            let end = min(start + chunkSize, chars.count)
            let piece = String(chars[start..<end])
            NSLog("SELFWARE_PROBE_CHUNK:%d/%d:%@", idx, total, piece)
        }
        NSLog("SELFWARE_DEVICE_PROBE_END")
    }

    nonisolated private static func sysctlString(_ name: String) -> String {
        var size: size_t = 0
        sysctlbyname(name, nil, &size, nil, 0)
        guard size > 0 else { return "unknown" }
        var buf = [CChar](repeating: 0, count: size)
        sysctlbyname(name, &buf, &size, nil, 0)
        return String(cString: buf)
    }

    nonisolated private static func sysctlInt64(_ name: String) -> Int64 {
        var val: Int64 = 0
        var size = MemoryLayout<Int64>.size
        if sysctlbyname(name, &val, &size, nil, 0) == 0 {
            return val
        }
        var val32: Int32 = 0
        var size32 = MemoryLayout<Int32>.size
        if sysctlbyname(name, &val32, &size32, nil, 0) == 0 {
            return Int64(val32)
        }
        return -1
    }

    nonisolated private static func probeFrameworkDlopen(_ paths: [String]) -> [String: [String: Any]] {
        var results: [String: [String: Any]] = [:]
        for path in paths {
            let shortName = URL(fileURLWithPath: path).lastPathComponent
            let already = dlopen(path, RTLD_NOLOAD | RTLD_LOCAL)
            let handle = already ?? dlopen(path, RTLD_LAZY | RTLD_LOCAL)
            if let h = handle {
                results[shortName] = ["loaded": true, "preloaded": already != nil]
                if already == nil {
                    // Keep Apple system frameworks resident safely (dlclose on dyld shared cache is a no-op anyway)
                    _ = h
                }
            } else {
                let err = dlerror().map { String(cString: $0) } ?? "not_found"
                results[shortName] = ["loaded": false, "error": err]
            }
        }
        return results
    }

    private final class ProbeNoRedirectDelegate: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
        var blockedRedirectStatusCode: Int?

        func urlSession(
            _ session: URLSession,
            task: URLSessionTask,
            willPerformHTTPRedirection response: HTTPURLResponse,
            newRequest request: URLRequest,
            completionHandler: @escaping (URLRequest?) -> Void
        ) {
            blockedRedirectStatusCode = response.statusCode
            completionHandler(nil)
        }
    }

    nonisolated private static func recordProbeOutcomeHonest(
        client: (any SelfwareSubstrateManaging)?,
        outcome: NetworkSocketOutcome
    ) {
        guard let client else { return }
        do {
            let ledger = try client.recordNetworkOutcome(outcome)
            if let ledger, ledger.ledgerDegraded || ledger.isFailClosedBlocked {
                client.markPrivacyLedgerDegraded(true)
            }
        } catch {
            client.markPrivacyLedgerDegraded(true)
        }
    }

    /// Gated loopback HTTP probe (`P1 #9a`):
    /// - Fails immediately with `0 B` TX when `policyController.airGapHardLocked == true`
    /// - Strictly validates URL via `URLComponents(url:)` requiring host in `{"127.0.0.1", "::1", "localhost"}` with zero userinfo
    /// - Blocks HTTP redirects via `URLSessionTaskDelegate` and guarantees `defer { session.invalidateAndCancel() }`.
    nonisolated public static func probeLoopback(
        _ urlString: String = "http://127.0.0.1/",
        policyController: AirGapPolicyController = .shared,
        client: (any SelfwareSubstrateManaging)? = nil
    ) -> [String: Any] {
        let trimmed = urlString.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              !trimmed.contains("@"),
              let parsedUrl = URL(string: trimmed),
              var components = URLComponents(url: parsedUrl, resolvingAgainstBaseURL: false),
              let scheme = components.scheme?.lowercased(),
              scheme == "http" || scheme == "https",
              components.user == nil,
              components.password == nil,
              let rawHost = components.host
        else {
            recordProbeOutcomeHonest(
                client: client,
                outcome: NetworkSocketOutcome(
                    purpose: "endpoint_probe",
                    url: urlString,
                    method: "GET",
                    txBytes: 0,
                    estimatedHeaderTxBytes: 0,
                    measuredBodyTxBytes: 0,
                    rxBytes: 0,
                    txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                    blocked: true,
                    blockReason: "invalid_loopback_url",
                    hardLocked: policyController.airGapHardLocked
                )
            )
            return ["reachable": false, "blocked": true, "tx_bytes": 0, "error": "invalid_loopback_url"]
        }
        if let port = components.port, port <= 0 || port > 65535 {
            recordProbeOutcomeHonest(
                client: client,
                outcome: NetworkSocketOutcome(
                    purpose: "endpoint_probe",
                    url: urlString,
                    method: "GET",
                    txBytes: 0,
                    estimatedHeaderTxBytes: 0,
                    measuredBodyTxBytes: 0,
                    rxBytes: 0,
                    txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                    blocked: true,
                    blockReason: "invalid_loopback_port",
                    hardLocked: policyController.airGapHardLocked
                )
            )
            return ["reachable": false, "blocked": true, "tx_bytes": 0, "error": "invalid_loopback_port"]
        }
        var cleanHost = rawHost.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if cleanHost.hasPrefix("[") && cleanHost.hasSuffix("]") && cleanHost.count >= 2 {
            cleanHost = String(cleanHost.dropFirst().dropLast())
        }
        guard cleanHost == "127.0.0.1" || cleanHost == "::1" || cleanHost == "localhost" else {
            recordProbeOutcomeHonest(
                client: client,
                outcome: NetworkSocketOutcome(
                    purpose: "endpoint_probe",
                    url: urlString,
                    method: "GET",
                    txBytes: 0,
                    estimatedHeaderTxBytes: 0,
                    measuredBodyTxBytes: 0,
                    rxBytes: 0,
                    txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                    blocked: true,
                    blockReason: "disallowed_loopback_host",
                    hardLocked: policyController.airGapHardLocked
                )
            )
            return ["reachable": false, "blocked": true, "tx_bytes": 0, "error": "disallowed_loopback_host"]
        }

        guard let preflightLoopbackUrl = components.url else {
            recordProbeOutcomeHonest(
                client: client,
                outcome: NetworkSocketOutcome(
                    purpose: "endpoint_probe",
                    url: urlString,
                    method: "GET",
                    txBytes: 0,
                    estimatedHeaderTxBytes: 0,
                    measuredBodyTxBytes: 0,
                    rxBytes: 0,
                    txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                    blocked: true,
                    blockReason: "invalid_loopback_url",
                    hardLocked: policyController.airGapHardLocked
                )
            )
            return ["reachable": false, "blocked": true, "tx_bytes": 0, "error": "invalid_loopback_url"]
        }

        // Gate via `canAuthorize` BEFORE `Darwin.socket(...)` or `task.resume()` (`P1 #7`)!
        if !policyController.canAuthorize(purpose: .authorizedEndpointProbe, url: preflightLoopbackUrl) {
            let isHard = policyController.airGapHardLocked
            let reason = isHard ? "air_gap_hard_locked" : "transfer_window_locked"
            recordProbeOutcomeHonest(
                client: client,
                outcome: NetworkSocketOutcome(
                    purpose: "endpoint_probe",
                    url: urlString,
                    method: "GET",
                    txBytes: 0,
                    estimatedHeaderTxBytes: 0,
                    measuredBodyTxBytes: 0,
                    rxBytes: 0,
                    txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                    blocked: true,
                    blockReason: reason,
                    hardLocked: isHard
                )
            )
            return ["reachable": false, "blocked": true, "tx_bytes": 0, "error": reason]
        }

        let t0 = CFAbsoluteTimeGetCurrent()
        var ephemeralServerFd: Int32 = -1
        var boundSelfPort: Int?
        if components.port == nil && scheme == "http" && cleanHost != "::1" {
            let sfd = socket(AF_INET, SOCK_STREAM, 0)
            guard sfd >= 0 else {
                recordProbeOutcomeHonest(
                    client: client,
                    outcome: NetworkSocketOutcome(
                        purpose: "endpoint_probe",
                        url: urlString,
                        method: "GET",
                        txBytes: 0,
                        estimatedHeaderTxBytes: 0,
                        measuredBodyTxBytes: 0,
                        rxBytes: 0,
                        txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                        blocked: false,
                        blockReason: "socket_failed",
                        hardLocked: policyController.airGapHardLocked
                    )
                )
                return ["reachable": false, "error": "socket_failed"]
            }
            var addr = sockaddr_in()
            addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
            addr.sin_family = sa_family_t(AF_INET)
            addr.sin_port = 0
            addr.sin_addr.s_addr = inet_addr("127.0.0.1")
            let bindOk = withUnsafePointer(to: &addr) { ptr in
                ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sa in
                    Darwin.bind(sfd, sa, socklen_t(MemoryLayout<sockaddr_in>.size)) == 0
                }
            }
            guard bindOk, listen(sfd, 1) == 0 else {
                close(sfd)
                recordProbeOutcomeHonest(
                    client: client,
                    outcome: NetworkSocketOutcome(
                        purpose: "endpoint_probe",
                        url: urlString,
                        method: "GET",
                        txBytes: 0,
                        estimatedHeaderTxBytes: 0,
                        measuredBodyTxBytes: 0,
                        rxBytes: 0,
                        txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                        blocked: false,
                        blockReason: "bind_or_listen_failed",
                        hardLocked: policyController.airGapHardLocked
                    )
                )
                return ["reachable": false, "error": "bind_or_listen_failed"]
            }
            var bound = sockaddr_in()
            var boundLen = socklen_t(MemoryLayout<sockaddr_in>.size)
            _ = withUnsafeMutablePointer(to: &bound) { ptr in
                ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sa in
                    getsockname(sfd, sa, &boundLen)
                }
            }
            let port = Int(UInt16(bigEndian: bound.sin_port))
            ephemeralServerFd = sfd
            boundSelfPort = port
            components.port = port
            if components.path.isEmpty {
                components.path = "/"
            }
            DispatchQueue.global(qos: .utility).async {
                var peer = sockaddr_in()
                var peerLen = socklen_t(MemoryLayout<sockaddr_in>.size)
                let accepted = withUnsafeMutablePointer(to: &peer) { ptr in
                    ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sa in
                        Darwin.accept(sfd, sa, &peerLen)
                    }
                }
                if accepted >= 0 {
                    var drain = [UInt8](repeating: 0, count: 512)
                    _ = Darwin.read(accepted, &drain, drain.count)
                    let okHttp = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                    _ = okHttp.withCString { Darwin.write(accepted, $0, okHttp.utf8.count) }
                    close(accepted)
                }
            }
        }
        defer {
            if ephemeralServerFd >= 0 {
                close(ephemeralServerFd)
            }
        }

        guard let targetUrl = components.url else {
            recordProbeOutcomeHonest(
                client: client,
                outcome: NetworkSocketOutcome(
                    purpose: "endpoint_probe",
                    url: urlString,
                    method: "GET",
                    txBytes: 0,
                    estimatedHeaderTxBytes: 0,
                    measuredBodyTxBytes: 0,
                    rxBytes: 0,
                    txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                    blocked: true,
                    blockReason: "invalid_loopback_url",
                    hardLocked: policyController.airGapHardLocked
                )
            )
            return ["reachable": false, "blocked": true, "tx_bytes": 0, "error": "invalid_loopback_url"]
        }

        let cfg = URLSessionConfiguration.ephemeral
        cfg.timeoutIntervalForRequest = 1.5
        cfg.timeoutIntervalForResource = 2.0
        cfg.waitsForConnectivity = false
        cfg.httpShouldSetCookies = false
        cfg.httpCookieAcceptPolicy = .never
        cfg.urlCache = nil
        cfg.connectionProxyDictionary = [:]
        let delegate = ProbeNoRedirectDelegate()
        let ownerKey = "DeviceLoopbackProbe.\(UUID().uuidString)"
        let session = URLSession(configuration: cfg, delegate: delegate, delegateQueue: nil)
        policyController.registerSession(session, ownerKey: ownerKey)
        defer {
            policyController.unregisterSession(ownerKey: ownerKey)
            session.invalidateAndCancel()
        }

        var req = URLRequest(url: targetUrl)
        req.httpMethod = "GET"
        req.httpShouldHandleCookies = false
        let txBreakdown = AirGapNetworkController.estimateHttpRequestTxBreakdown(for: req)

        let sem = DispatchSemaphore(value: 0)
        var out: [String: Any] = ["reachable": false, "error": "timeout"]
        final class LoopbackTokenBox: @unchecked Sendable {
            let lock = NSLock()
            var token: UUID?
            var recorded = false
            func markRecordedOnce() -> Bool {
                lock.lock()
                defer { lock.unlock() }
                if recorded { return false }
                recorded = true
                return true
            }
        }
        let tokenBox = LoopbackTokenBox()

        let task = session.dataTask(with: req) { data, response, error in
            guard tokenBox.markRecordedOnce() else {
                sem.signal()
                return
            }
            policyController.completeTask(tokenBox.token)
            let ms = ((CFAbsoluteTimeGetCurrent() - t0) * 1000.0 * 10.0).rounded() / 10.0
            let rxBytes = UInt64(data?.count ?? 0)
            let statusCode = (response as? HTTPURLResponse)?.statusCode
            if policyController.airGapHardLocked {
                out = ["reachable": false, "blocked": true, "latency_ms": ms, "error": "air_gap_hard_locked"]
                recordProbeOutcomeHonest(
                    client: client,
                    outcome: NetworkSocketOutcome(
                        purpose: "endpoint_probe",
                        url: targetUrl.absoluteString,
                        resolvedIp: cleanHost == "localhost" ? "127.0.0.1" : cleanHost,
                        method: "GET",
                        statusCode: statusCode,
                        txBytes: txBreakdown.totalBytes,
                        estimatedHeaderTxBytes: txBreakdown.headerBytes,
                        measuredBodyTxBytes: txBreakdown.bodyBytes,
                        rxBytes: rxBytes,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: true,
                        blockReason: "cancelled_by_hard_lock",
                        hardLocked: true
                    )
                )
            } else if let redirCode = delegate.blockedRedirectStatusCode {
                out = ["reachable": false, "blocked": true, "http_status": redirCode, "latency_ms": ms, "error": "redirect_blocked_\(redirCode)"]
                recordProbeOutcomeHonest(
                    client: client,
                    outcome: NetworkSocketOutcome(
                        purpose: "endpoint_probe",
                        url: targetUrl.absoluteString,
                        resolvedIp: cleanHost == "localhost" ? "127.0.0.1" : cleanHost,
                        method: "GET",
                        statusCode: redirCode,
                        txBytes: txBreakdown.totalBytes,
                        estimatedHeaderTxBytes: txBreakdown.headerBytes,
                        measuredBodyTxBytes: txBreakdown.bodyBytes,
                        rxBytes: rxBytes,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: true,
                        blockReason: "redirect_blocked_\(redirCode)",
                        hardLocked: false
                    )
                )
            } else if let http = response as? HTTPURLResponse {
                if (300..<400).contains(http.statusCode) {
                    out = ["reachable": false, "blocked": true, "http_status": http.statusCode, "latency_ms": ms, "error": "redirect_blocked_\(http.statusCode)"]
                    recordProbeOutcomeHonest(
                        client: client,
                        outcome: NetworkSocketOutcome(
                            purpose: "endpoint_probe",
                            url: targetUrl.absoluteString,
                            resolvedIp: cleanHost == "localhost" ? "127.0.0.1" : cleanHost,
                            method: "GET",
                            statusCode: http.statusCode,
                            txBytes: txBreakdown.totalBytes,
                            estimatedHeaderTxBytes: txBreakdown.headerBytes,
                            measuredBodyTxBytes: txBreakdown.bodyBytes,
                            rxBytes: rxBytes,
                            txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                            blocked: true,
                            blockReason: "redirect_blocked_\(http.statusCode)",
                            hardLocked: false
                        )
                    )
                } else {
                    var okOut: [String: Any] = [
                        "reachable": (200..<300).contains(http.statusCode),
                        "http_status": http.statusCode,
                        "latency_ms": ms,
                    ]
                    if let port = boundSelfPort ?? components.port {
                        okOut["port"] = port
                    }
                    out = okOut
                    recordProbeOutcomeHonest(
                        client: client,
                        outcome: NetworkSocketOutcome(
                            purpose: "endpoint_probe",
                            url: targetUrl.absoluteString,
                            resolvedIp: cleanHost == "localhost" ? "127.0.0.1" : cleanHost,
                            method: "GET",
                            statusCode: http.statusCode,
                            txBytes: txBreakdown.totalBytes,
                            estimatedHeaderTxBytes: txBreakdown.headerBytes,
                            measuredBodyTxBytes: txBreakdown.bodyBytes,
                            rxBytes: rxBytes,
                            txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                            blocked: false,
                            hardLocked: false
                        )
                    )
                }
            } else if let error {
                out = ["reachable": false, "latency_ms": ms, "error": error.localizedDescription]
                recordProbeOutcomeHonest(
                    client: client,
                    outcome: NetworkSocketOutcome(
                        purpose: "endpoint_probe",
                        url: targetUrl.absoluteString,
                        resolvedIp: cleanHost == "localhost" ? "127.0.0.1" : cleanHost,
                        method: "GET",
                        statusCode: statusCode,
                        txBytes: txBreakdown.totalBytes,
                        estimatedHeaderTxBytes: txBreakdown.headerBytes,
                        measuredBodyTxBytes: txBreakdown.bodyBytes,
                        rxBytes: rxBytes,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: false,
                        blockReason: error.localizedDescription,
                        hardLocked: false
                    )
                )
            }
            sem.signal()
        }

        guard policyController.canAuthorize(purpose: .authorizedEndpointProbe, url: targetUrl),
              let token = policyController.authorizeAndRegisterTask(
                  task: task,
                  purpose: .authorizedEndpointProbe,
                  url: targetUrl,
                  session: session,
                  ownerKey: ownerKey
              )
        else {
            task.cancel()
            let isHard = policyController.airGapHardLocked
            let reason = isHard ? "air_gap_hard_locked" : "transfer_window_locked"
            recordProbeOutcomeHonest(
                client: client,
                outcome: NetworkSocketOutcome(
                    purpose: "endpoint_probe",
                    url: targetUrl.absoluteString,
                    method: "GET",
                    txBytes: 0,
                    estimatedHeaderTxBytes: 0,
                    measuredBodyTxBytes: 0,
                    rxBytes: 0,
                    txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                    blocked: true,
                    blockReason: reason,
                    hardLocked: isHard
                )
            )
            return ["reachable": false, "blocked": true, "tx_bytes": 0, "error": reason]
        }
        tokenBox.token = token
        task.resume()
        let waitResult = sem.wait(timeout: .now() + 2.5)
        if waitResult == .timedOut, tokenBox.markRecordedOnce() {
            task.cancel()
            recordProbeOutcomeHonest(
                client: client,
                outcome: NetworkSocketOutcome(
                    purpose: "endpoint_probe",
                    url: targetUrl.absoluteString,
                    resolvedIp: cleanHost == "localhost" ? "127.0.0.1" : cleanHost,
                    method: "GET",
                    txBytes: txBreakdown.totalBytes,
                    estimatedHeaderTxBytes: txBreakdown.headerBytes,
                    measuredBodyTxBytes: txBreakdown.bodyBytes,
                    rxBytes: 0,
                    txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                    blocked: false,
                    blockReason: "timeout",
                    hardLocked: policyController.airGapHardLocked
                )
            )
        }
        policyController.completeTask(token)
        return out
    }

    nonisolated public static func probeHttpsHead(
        _ urlString: String,
        policyController: AirGapPolicyController = .shared,
        client: (any SelfwareSubstrateManaging)? = nil,
        dnsResolver: AirGapNetworkController.DnsResolver? = nil
    ) -> [String: Any] {
        let trimmed = urlString.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              !trimmed.contains("@"),
              let url = URL(string: trimmed),
              let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              components.scheme?.lowercased() == "https",
              components.user == nil,
              components.password == nil,
              let rawHost = components.host,
              !rawHost.isEmpty
        else {
            recordProbeOutcomeHonest(
                client: client,
                outcome: NetworkSocketOutcome(
                    purpose: "endpoint_probe",
                    url: urlString,
                    method: "HEAD",
                    txBytes: 0,
                    estimatedHeaderTxBytes: 0,
                    measuredBodyTxBytes: 0,
                    rxBytes: 0,
                    txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                    blocked: true,
                    blockReason: "bad_url",
                    hardLocked: policyController.airGapHardLocked
                )
            )
            return ["reachable": false, "blocked": true, "error": "bad_url"]
        }
        if let port = components.port, port <= 0 || port > 65535 {
            recordProbeOutcomeHonest(
                client: client,
                outcome: NetworkSocketOutcome(
                    purpose: "endpoint_probe",
                    url: urlString,
                    method: "HEAD",
                    txBytes: 0,
                    estimatedHeaderTxBytes: 0,
                    measuredBodyTxBytes: 0,
                    rxBytes: 0,
                    txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                    blocked: true,
                    blockReason: "bad_url",
                    hardLocked: policyController.airGapHardLocked
                )
            )
            return ["reachable": false, "blocked": true, "error": "bad_url"]
        }

        // Gate via `canAuthorize` BEFORE `getaddrinfo` DNS resolution or `task.resume()` (`P1 #7`)!
        if !policyController.canAuthorize(purpose: .authorizedEndpointProbe, url: url) {
            let isHard = policyController.airGapHardLocked
            let reason = isHard ? "air_gap_hard_locked" : "transfer_window_locked"
            recordProbeOutcomeHonest(
                client: client,
                outcome: NetworkSocketOutcome(
                    purpose: "endpoint_probe",
                    url: urlString,
                    method: "HEAD",
                    txBytes: 0,
                    estimatedHeaderTxBytes: 0,
                    measuredBodyTxBytes: 0,
                    rxBytes: 0,
                    txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                    blocked: true,
                    blockReason: reason,
                    hardLocked: isHard
                )
            )
            return ["reachable": false, "blocked": true, "tx_bytes": 0, "error": reason]
        }

        var cleanHost = rawHost.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if cleanHost.hasPrefix("[") && cleanHost.hasSuffix("]") && cleanHost.count >= 2 {
            cleanHost = String(cleanHost.dropFirst().dropLast())
        }

        // P1 #9b: Resolve host & enforce globally routable public unicast IP before IP-pinned TLS connect!
        let resolver = dnsResolver ?? { host in
            try AirGapNetworkController.resolveHostWithGetAddrInfo(host)
        }
        let resolvedIps: [String]
        do {
            if SovereignIpPinnedHttpsURLProtocol.isNumericIpLiteral(cleanHost) {
                resolvedIps = [cleanHost]
            } else {
                resolvedIps = try resolver(cleanHost)
            }
            guard !resolvedIps.isEmpty else {
                throw AirGapNetworkError.dnsResolutionFailed(host: cleanHost, detail: "Zero IPv4/IPv6 records")
            }
            for ip in resolvedIps {
                guard HuggingFaceRedirectValidator.isGloballyRoutablePublicIp(ip) else {
                    throw AirGapNetworkError.disallowedResolvedIp(host: cleanHost, ip: ip)
                }
            }
        } catch {
            recordProbeOutcomeHonest(
                client: client,
                outcome: NetworkSocketOutcome(
                    purpose: "endpoint_probe",
                    url: urlString,
                    method: "HEAD",
                    txBytes: 0,
                    estimatedHeaderTxBytes: 0,
                    measuredBodyTxBytes: 0,
                    rxBytes: 0,
                    txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                    blocked: true,
                    blockReason: error.localizedDescription,
                    hardLocked: false
                )
            )
            return ["reachable": false, "blocked": true, "error": error.localizedDescription]
        }

        guard let firstIp = resolvedIps.first,
              let canonicalPinnedIp = AirGapNetworkController.canonicalizeIpAddress(firstIp)
        else {
            recordProbeOutcomeHonest(
                client: client,
                outcome: NetworkSocketOutcome(
                    purpose: "endpoint_probe",
                    url: urlString,
                    method: "HEAD",
                    txBytes: 0,
                    estimatedHeaderTxBytes: 0,
                    measuredBodyTxBytes: 0,
                    rxBytes: 0,
                    txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                    blocked: true,
                    blockReason: "dns_canonicalization_failed",
                    hardLocked: policyController.airGapHardLocked
                )
            )
            return ["reachable": false, "blocked": true, "error": "dns_canonicalization_failed"]
        }

        let sem = DispatchSemaphore(value: 0)
        var out: [String: Any] = ["reachable": false, "error": "timeout"]
        let t0 = CFAbsoluteTimeGetCurrent()

        let authorizedCanonicalIps = Set(resolvedIps.compactMap { AirGapNetworkController.canonicalizeIpAddress($0) })
        let cfg = SovereignIpPinnedHttpsURLProtocol.makePinnedSessionConfiguration(
            timeoutIntervalForRequest: 3.5,
            timeoutIntervalForResource: 4.0
        )
        cfg.connectionProxyDictionary = [:]
        let delegate = ProbeNoRedirectDelegate()
        let ownerKey = "DeviceEndpointProbe.\(UUID().uuidString)"
        let session = URLSession(configuration: cfg, delegate: delegate, delegateQueue: nil)
        policyController.registerSession(session, ownerKey: ownerKey)
        defer {
            policyController.unregisterSession(ownerKey: ownerKey)
            session.invalidateAndCancel()
        }

        var req = URLRequest(url: url)
        req.httpMethod = "HEAD"
        req.httpShouldHandleCookies = false
        req.setValue("SelfwareDeviceProbe/0.9.17", forHTTPHeaderField: "User-Agent")
        let txBreakdown = AirGapNetworkController.estimateHttpRequestTxBreakdown(for: req)
        let resolvedPort: UInt16 = {
            if let p = components.port, p > 0, p <= 65535 {
                return UInt16(p)
            }
            return 443
        }()
        SovereignIpPinnedHttpsURLProtocol.pin(
            &req,
            validatedIp: canonicalPinnedIp,
            authorizedCanonicalIps: authorizedCanonicalIps,
            originalHostname: cleanHost,
            port: resolvedPort,
            useTls: true,
            requireMeshBoundary: false,
            allowRedirects: false,
            enforceGlobalHardLock: policyController === AirGapPolicyController.shared,
            isHardLockedCheck: { [weak policyController] in policyController?.airGapHardLocked ?? true }
        )

        final class ProbeTokenBox: @unchecked Sendable {
            let lock = NSLock()
            var token: UUID?
            var recorded = false
            func markRecordedOnce() -> Bool {
                lock.lock()
                defer { lock.unlock() }
                if recorded { return false }
                recorded = true
                return true
            }
        }
        let tokenBox = ProbeTokenBox()

        let task = session.dataTask(with: req) { data, response, error in
            guard tokenBox.markRecordedOnce() else {
                sem.signal()
                return
            }
            policyController.completeTask(tokenBox.token)
            let ms = ((CFAbsoluteTimeGetCurrent() - t0) * 1000.0 * 10.0).rounded() / 10.0
            let rxBytes = UInt64(data?.count ?? 0)
            let statusCode = (response as? HTTPURLResponse)?.statusCode
            if policyController.airGapHardLocked {
                out = ["reachable": false, "blocked": true, "latency_ms": ms, "error": "air_gap_hard_locked"]
                recordProbeOutcomeHonest(
                    client: client,
                    outcome: NetworkSocketOutcome(
                        purpose: "endpoint_probe",
                        url: urlString,
                        resolvedIp: canonicalPinnedIp,
                        method: "HEAD",
                        statusCode: statusCode,
                        txBytes: txBreakdown.totalBytes,
                        estimatedHeaderTxBytes: txBreakdown.headerBytes,
                        measuredBodyTxBytes: txBreakdown.bodyBytes,
                        rxBytes: rxBytes,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: true,
                        blockReason: "cancelled_by_hard_lock",
                        hardLocked: true
                    )
                )
            } else if let redirCode = delegate.blockedRedirectStatusCode {
                out = ["reachable": false, "blocked": true, "http_status": redirCode, "latency_ms": ms, "error": "redirect_blocked_\(redirCode)"]
                recordProbeOutcomeHonest(
                    client: client,
                    outcome: NetworkSocketOutcome(
                        purpose: "endpoint_probe",
                        url: urlString,
                        resolvedIp: canonicalPinnedIp,
                        method: "HEAD",
                        statusCode: redirCode,
                        txBytes: txBreakdown.totalBytes,
                        estimatedHeaderTxBytes: txBreakdown.headerBytes,
                        measuredBodyTxBytes: txBreakdown.bodyBytes,
                        rxBytes: rxBytes,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: true,
                        blockReason: "redirect_blocked_\(redirCode)",
                        hardLocked: false
                    )
                )
            } else if let http = response as? HTTPURLResponse {
                if (300..<400).contains(http.statusCode) {
                    out = ["reachable": false, "blocked": true, "http_status": http.statusCode, "latency_ms": ms, "error": "redirect_blocked_\(http.statusCode)"]
                    recordProbeOutcomeHonest(
                        client: client,
                        outcome: NetworkSocketOutcome(
                            purpose: "endpoint_probe",
                            url: urlString,
                            resolvedIp: canonicalPinnedIp,
                            method: "HEAD",
                            statusCode: http.statusCode,
                            txBytes: txBreakdown.totalBytes,
                            estimatedHeaderTxBytes: txBreakdown.headerBytes,
                            measuredBodyTxBytes: txBreakdown.bodyBytes,
                            rxBytes: rxBytes,
                            txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                            blocked: true,
                            blockReason: "redirect_blocked_\(http.statusCode)",
                            hardLocked: false
                        )
                    )
                } else {
                    out = ["reachable": true, "http_status": http.statusCode, "resolved_ip": canonicalPinnedIp, "latency_ms": ms]
                    recordProbeOutcomeHonest(
                        client: client,
                        outcome: NetworkSocketOutcome(
                            purpose: "endpoint_probe",
                            url: urlString,
                            resolvedIp: canonicalPinnedIp,
                            method: "HEAD",
                            statusCode: http.statusCode,
                            txBytes: txBreakdown.totalBytes,
                            estimatedHeaderTxBytes: txBreakdown.headerBytes,
                            measuredBodyTxBytes: txBreakdown.bodyBytes,
                            rxBytes: rxBytes,
                            txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                            blocked: false,
                            hardLocked: false
                        )
                    )
                }
            } else if let error {
                out = ["reachable": false, "latency_ms": ms, "error": error.localizedDescription]
                recordProbeOutcomeHonest(
                    client: client,
                    outcome: NetworkSocketOutcome(
                        purpose: "endpoint_probe",
                        url: urlString,
                        resolvedIp: canonicalPinnedIp,
                        method: "HEAD",
                        statusCode: statusCode,
                        txBytes: txBreakdown.totalBytes,
                        estimatedHeaderTxBytes: txBreakdown.headerBytes,
                        measuredBodyTxBytes: txBreakdown.bodyBytes,
                        rxBytes: rxBytes,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: false,
                        blockReason: error.localizedDescription,
                        hardLocked: false
                    )
                )
            }
            sem.signal()
        }

        guard policyController.canAuthorize(purpose: .authorizedEndpointProbe, url: url),
              let token = policyController.authorizeAndRegisterTask(
                  task: task,
                  purpose: .authorizedEndpointProbe,
                  url: url,
                  session: session,
                  ownerKey: ownerKey
              )
        else {
            task.cancel()
            let isHard = policyController.airGapHardLocked
            let reason = isHard ? "air_gap_hard_locked" : "transfer_window_locked"
            recordProbeOutcomeHonest(
                client: client,
                outcome: NetworkSocketOutcome(
                    purpose: "endpoint_probe",
                    url: urlString,
                    method: "HEAD",
                    txBytes: 0,
                    estimatedHeaderTxBytes: 0,
                    measuredBodyTxBytes: 0,
                    rxBytes: 0,
                    txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                    blocked: true,
                    blockReason: reason,
                    hardLocked: isHard
                )
            )
            return ["reachable": false, "blocked": true, "tx_bytes": 0, "error": reason]
        }
        tokenBox.token = token
        task.resume()
        let httpsWaitResult = sem.wait(timeout: .now() + 4.5)
        if httpsWaitResult == .timedOut, tokenBox.markRecordedOnce() {
            task.cancel()
            recordProbeOutcomeHonest(
                client: client,
                outcome: NetworkSocketOutcome(
                    purpose: "endpoint_probe",
                    url: urlString,
                    resolvedIp: canonicalPinnedIp,
                    method: "HEAD",
                    txBytes: txBreakdown.totalBytes,
                    estimatedHeaderTxBytes: txBreakdown.headerBytes,
                    measuredBodyTxBytes: txBreakdown.bodyBytes,
                    rxBytes: 0,
                    txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                    blocked: false,
                    blockReason: "timeout",
                    hardLocked: policyController.airGapHardLocked
                )
            )
        }
        policyController.completeTask(token)
        return out
    }

    nonisolated private static func collectFullProbePayload() -> (title: String, summary: [(String, String)], json: String) {
        let hwMachine = sysctlString("hw.machine")
        let hwModel = sysctlString("hw.model")
        let ncpu = sysctlInt64("hw.ncpu")
        let pCores = sysctlInt64("hw.perflevel0.physicalcpu")
        let eCores = sysctlInt64("hw.perflevel1.physicalcpu")
        let pageSize = sysctlInt64("hw.pagesize")
        let physMemMb = Int(ProcessInfo.processInfo.physicalMemory / (1024 * 1024))
        let jetsamAvailMb = ApplePeripheralBridge.probeJetsamAvailableMemoryMb().map { Int($0) } ?? -1
        let osMeta = ApplePeripheralBridge.probeOsVersionMetadata()
        let storage = ApplePeripheralBridge.probeLocalStorageCapacityMb()
        let display = ApplePeripheralBridge.probeDisplayMetrics()

        // 1. Metal GPU probe
        var metalInfo: [String: Any] = ["available": false]
        if let dev = MTLCreateSystemDefaultDevice() {
            var families: [String] = []
            if dev.supportsFamily(.apple7) { families.append("apple7") }
            if dev.supportsFamily(.apple8) { families.append("apple8") }
            if dev.supportsFamily(.apple9) { families.append("apple9") }
            if dev.supportsFamily(.metal3) { families.append("metal3") }
            if #available(iOS 26.0, macOS 26.0, *) {
                if let apple10 = MTLGPUFamily(rawValue: 1010), dev.supportsFamily(apple10) {
                    families.append("apple10")
                }
                #if !targetEnvironment(simulator)
                if let metal4 = MTLGPUFamily(rawValue: 5002), dev.supportsFamily(metal4) {
                    families.append("metal4")
                }
                #endif
            }
            metalInfo = [
                "available": true,
                "name": dev.name,
                "recommended_max_working_set_mb": Int(dev.recommendedMaxWorkingSetSize / (1024 * 1024)),
                "max_buffer_length_mb": Int(dev.maxBufferLength / (1024 * 1024)),
                "has_unified_memory": dev.hasUnifiedMemory,
                "supports_apple9_bfloat16": dev.supportsFamily(.apple9),
                "max_threads_per_threadgroup": dev.maxThreadsPerThreadgroup.width,
                "max_threadgroup_memory_bytes": dev.maxThreadgroupMemoryLength,
                "supports_dynamic_libraries": dev.supportsDynamicLibraries,
                "supports_raytracing": dev.supportsRaytracing,
                "supports_32bit_float_filtering": dev.supports32BitFloatFiltering,
                "families": families,
            ]
        }

        // 2. CoreML / Apple Neural Engine probe
        var coreMlDevices: [[String: Any]] = []
        var aneCores = 0
        if #available(iOS 17.0, macOS 14.0, *) {
            for comp in MLComputeDevice.allComputeDevices {
                switch comp {
                case .cpu:
                    coreMlDevices.append(["kind": "cpu"])
                case .gpu:
                    coreMlDevices.append(["kind": "gpu"])
                case .neuralEngine(let ne):
                    aneCores = ne.totalCoreCount
                    coreMlDevices.append(["kind": "neural_engine", "total_core_count": ne.totalCoreCount])
                @unknown default:
                    coreMlDevices.append(["kind": "unknown"])
                }
            }
        } else {
            coreMlDevices.append(["kind": "unenumerated_pre_ios17"])
        }

        // 3. Dynamic framework dlopen probes (18 Apple system frameworks)
        let fwPaths = [
            "/System/Library/Frameworks/Metal.framework/Metal",
            "/System/Library/Frameworks/MetalPerformanceShaders.framework/MetalPerformanceShaders",
            "/System/Library/Frameworks/MetalPerformanceShadersGraph.framework/MetalPerformanceShadersGraph",
            "/System/Library/Frameworks/CoreML.framework/CoreML",
            "/System/Library/Frameworks/Accelerate.framework/Accelerate",
            "/System/Library/Frameworks/FoundationModels.framework/FoundationModels",
            "/System/Library/Frameworks/Vision.framework/Vision",
            "/System/Library/Frameworks/Speech.framework/Speech",
            "/System/Library/Frameworks/AVFoundation.framework/AVFoundation",
            "/System/Library/Frameworks/CoreNFC.framework/CoreNFC",
            "/System/Library/Frameworks/CoreBluetooth.framework/CoreBluetooth",
            "/System/Library/Frameworks/CoreMotion.framework/CoreMotion",
            "/System/Library/Frameworks/CoreLocation.framework/CoreLocation",
            "/System/Library/Frameworks/CoreHaptics.framework/CoreHaptics",
            "/System/Library/Frameworks/NearbyInteraction.framework/NearbyInteraction",
            "/System/Library/Frameworks/LocalAuthentication.framework/LocalAuthentication",
            "/System/Library/Frameworks/HealthKit.framework/HealthKit",
            "/System/Library/Frameworks/AccessorySetupKit.framework/AccessorySetupKit",
        ]
        let fwProbes = probeFrameworkDlopen(fwPaths)

        // 4. Hardware HAL & OS service probes
        let speechRec = SFSpeechRecognizer(locale: Locale(identifier: "en-US"))
        let voices = AVSpeechSynthesisVoice.speechVoices()
        let enhancedVoices = voices.filter { $0.quality == .enhanced || $0.quality == .premium }.count

        let laCtx = LAContext()
        var laErr: NSError?
        let bioCanEval = laCtx.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &laErr)
        let bioType: String
        switch laCtx.biometryType {
        case .faceID: bioType = "face_id"
        case .touchID: bioType = "touch_id"
        case .opticID: bioType = "optic_id"
        default: bioType = "none"
        }

        var nfcAvailable = false
        var hapticsAvailable = false
        var accelAvail = false
        var gyroAvail = false
        var magAvail = false
        var baroAvail = false
        #if os(iOS)
        #if canImport(CoreNFC)
        nfcAvailable = NFCNDEFReaderSession.readingAvailable
        #endif
        #if canImport(CoreHaptics)
        hapticsAvailable = CHHapticEngine.capabilitiesForHardware().supportsHaptics
        #endif
        #if canImport(CoreMotion)
        let mm = CMMotionManager()
        accelAvail = mm.isAccelerometerAvailable
        gyroAvail = mm.isGyroAvailable
        magAvail = mm.isMagnetometerAvailable
        baroAvail = CMAltimeter.isRelativeAltitudeAvailable()
        #endif
        #endif

        // 5. Rust C-ABI Sovereign Air-Gap Engine Probe (BEFORE any network checks!)
        let tmpRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw_ios_probe_\(UUID().uuidString.prefix(8))", isDirectory: true)
        let modelsDir = tmpRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tmpRoot.appendingPathComponent("vault", isDirectory: true)
        try? FileManager.default.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try? FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)

        var rustSection: [String: Any] = [:]
        var probeClientForNetworkAccounting: SelfwareCoreClient?
        do {
            let keychain = SelfwareKeychainVaultKey(
                service: "design.selfware.probe",
                account: "probe-\(UUID().uuidString.prefix(8))"
            )
            let client = try SelfwareCoreClient(
                modelsDirectory: modelsDir,
                vaultDirectory: vaultDir,
                keychain: keychain,
                privacyMode: .sovereignDeviceOnly,
                maxContext: 4096,
                kvPrecision: .q8_0
            )
            probeClientForNetworkAccounting = client
            let ledger = try client.privacyLedger()
            let dp = try client.probeDevice()
            let overrideJson = ApplePeripheralBridge.probeCompatibilityProbeOverrideJson(verifySha256: false)
            let compat = try client.evaluateModelCompatibility(
                probeOverrideJson: overrideJson,
                modelsDir: modelsDir,
                contextLen: 4096
            )
            let serviceMapJson = ApplePeripheralBridge.probeDeviceServiceMapJson()
            let prompt = try client.buildDevicePrompt(capabilityMapJson: serviceMapJson, appId: String?.none)

            var rustBench: [String: Int] = [:]
            if let benchStr = try? client.benchmarkPeripherals(iterations: 300),
               let bData = benchStr.data(using: .utf8),
               let bObj = (try? JSONSerialization.jsonObject(with: bData)) as? [String: Any],
               let reportObj = (bObj["report"] as? [String: Any]) ?? bObj as [String: Any]?,
               let metrics = reportObj["metrics"] as? [[String: Any]]
            {
                let wanted: Set<String> = [
                    "policy_check_allow_ble",
                    "policy_panic_kill_switch_12",
                    "ble_decode_heart_rate_2a37",
                    "ndef_encode_decode_2rec",
                    "recommend_peripherals_prompt",
                ]
                for m in metrics {
                    if let name = m["name"] as? String, wanted.contains(name),
                       let ops = m["ops_per_sec"] as? Double
                    {
                        rustBench[name] = Int(ops.rounded())
                    }
                }
            }

            let modelsArr: [[String: Any]] = compat.models.map { m in
                [
                    "id": m.modelId,
                    "tier": m.tier,
                    "status": m.status.rawValue,
                    "est_ram_mb": m.estimatedRamMb,
                ]
            }

            rustSection = [
                "vault_init_ok": true,
                "airgap_cloud_bytes_ledger": ledger.cloudBytesSent,
                "device_profile": [
                    "ram_mb": dp.totalRamBytes / (1024 * 1024),
                    "avail_ram_mb": dp.availableRamBytes / (1024 * 1024),
                    "gpu_backend": dp.gpuBackend,
                    "kv_precision": String(describing: dp.recommendedKvPrecision),
                    "max_context": dp.recommendedMaxContext,
                    "tier": dp.jetsamTier,
                ],
                "recommended_kv_precision": String(describing: dp.recommendedKvPrecision),
                "models": modelsArr,
                "device_prompt_chars": prompt.prompt.count,
                "ready_endpoints_count": prompt.readyCount,
                "permission_required_count": prompt.permissionRequiredCount,
                "unavailable_endpoints_count": prompt.unavailableCount,
                "rust_benchmarks_ops_per_sec": rustBench,
            ]
        } catch {
            rustSection = ["vault_init_ok": false, "error": error.localizedDescription]
        }
        defer {
            probeClientForNetworkAccounting?.close()
            try? FileManager.default.removeItem(at: tmpRoot)
        }

        // 6. Optional Network & Endpoint Reachability Probe (strictly after Air-Gap 0 B check and gated by AirGapPolicyController.shared)
        let networkSection: [String: Any] = [
            "loopback_127_0_0_1": probeLoopback(client: probeClientForNetworkAccounting),
            "huggingface_co": probeHttpsHead("https://huggingface.co", client: probeClientForNetworkAccounting),
            "api_hubapi_com": probeHttpsHead("https://api.hubapi.com", client: probeClientForNetworkAccounting),
            "dns_google": probeHttpsHead("https://dns.google", client: probeClientForNetworkAccounting),
        ]

        let rootObj: [String: Any] = [
            "identity": [
                "platform": "ios",
                "os_type": osMeta.osType,
                "os_version": osMeta.osVersion,
                "hw_machine": hwMachine,
                "hw_model": hwModel,
                "device_model_label": osMeta.deviceModel,
                "cpu_total_cores": ncpu,
                "cpu_perf_cores": pCores,
                "cpu_eff_cores": eCores,
                "page_size_bytes": pageSize,
            ],
            "memory_and_display": [
                "total_ram_mb": physMemMb,
                "jetsam_available_mb": jetsamAvailMb,
                "thermal_state": ProcessInfo.processInfo.thermalState.rawValue,
                "low_power_mode": ProcessInfo.processInfo.isLowPowerModeEnabled,
                "storage_avail_mb": Int(storage.availableMb),
                "storage_total_mb": Int(storage.totalMb),
                "display_refresh_hz": display.refreshRateHz,
                "display_px": "\(display.screenWidthPx)x\(display.screenHeightPx)",
                "display_viewport_class": display.viewportClass,
            ],
            "metal_gpu": metalInfo,
            "coreml_compute_devices": coreMlDevices,
            "frameworks_dlopen": fwProbes,
            "hal_endpoints": [
                "biometry_type": bioType,
                "biometry_can_evaluate": bioCanEval,
                "nfc_ndef_available": nfcAvailable,
                "core_haptics_available": hapticsAvailable,
                "accelerometer": accelAvail,
                "gyroscope": gyroAvail,
                "magnetometer": magAvail,
                "barometer_altimeter": baroAvail,
                "speech_on_device_en_us": speechRec?.supportsOnDeviceRecognition ?? false,
                "speech_available_en_us": speechRec?.isAvailable ?? false,
                "tts_total_voices": voices.count,
                "tts_enhanced_voices": enhancedVoices,
            ],
            "rust_engine": rustSection,
            "network_endpoints": networkSection,
            "release_preflight": SovereignExportComplianceDiagnostics.diagnosticPayload(),
        ]

        let jsonData = (try? JSONSerialization.data(withJSONObject: rootObj, options: [.sortedKeys])) ?? Data("{}".utf8)
        let jsonStr = String(data: jsonData, encoding: .utf8) ?? "{}"

        let gpuName = (metalInfo["name"] as? String) ?? "none"
        let fmLoaded = (fwProbes["FoundationModels"]?["loaded"] as? Bool) == true
        let hfOk = (networkSection["huggingface_co"] as? [String: Any])?["reachable"] as? Bool == true
        let hsOk = (networkSection["api_hubapi_com"] as? [String: Any])?["reachable"] as? Bool == true

        let osLabel = osMeta.osVersion.lowercased().hasPrefix(osMeta.osType.lowercased())
            ? osMeta.osVersion
            : "\(osMeta.osType) \(osMeta.osVersion)"
        let measuredCloudSummary: String = {
            guard let ledger = try? probeClientForNetworkAccounting?.privacyLedger() else {
                return "Unmeasured Cloud"
            }
            if ledger.ledgerDegraded || ledger.isFailClosedBlocked {
                return "Degraded Ledger (\(ledger.cloudBytesSent) B Cloud)"
            }
            return "\(ledger.cloudBytesSent) B Cloud (measured)"
        }()
        let summary: [(String, String)] = [
            ("Hardware", "\(hwMachine) (\(osLabel))"),
            ("CPU / Page", "\(ncpu)c (\(pCores)P+\(eCores)E) · \(pageSize) B page"),
            ("RAM / Jetsam", "\(physMemMb) MB total · \(jetsamAvailMb) MB Jetsam ceiling"),
            ("Metal GPU", "\(gpuName) (\(metalInfo["recommended_max_working_set_mb"] ?? 0) MB max WS)"),
            ("Apple ANE", "\(aneCores) Neural Engine cores"),
            ("FoundationModels", fmLoaded ? "LOADED (iOS 26 on-device LLM)" : "not present on this OS"),
            ("Biometric / NFC", "\(bioType) · NFC=\(nfcAvailable) · Haptics=\(hapticsAvailable)"),
            ("Speech / Voices", "On-device=\(speechRec?.supportsOnDeviceRecognition ?? false) · \(voices.count) TTS (\(enhancedVoices) enhanced)"),
            ("Air-Gap Vault", "\(measuredCloudSummary) · KV=\(rustSection["recommended_kv_precision"] ?? "?")"),
            ("Export Compliance", SovereignExportComplianceDiagnostics.releasePreflightStatus),
            ("Endpoints", "HF=\(hfOk) · HubSpot=\(hsOk) · Loopback=\((networkSection["loopback_127_0_0_1"] as? [String: Any])?["reachable"] ?? false)"),
        ]

        return ("\(hwMachine) · \(osLabel)", summary, jsonStr)
    }
}
