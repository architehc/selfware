import CryptoKit
import Darwin
import Foundation
import Security
import SelfwareCoreBridge
import SwiftUI

// Re-export canonical DeviceMeshHub wire models from SelfwareCoreBridge.
public typealias MobilePendingApproval = SelfwareCoreBridge.MobilePendingApproval
public typealias MeshPairAckEnvelope = SelfwareCoreBridge.MeshPairAckEnvelope
public typealias MeshApprovalsPollEnvelope = SelfwareCoreBridge.MeshApprovalsPollEnvelope
public typealias MeshDecideAckEnvelope = SelfwareCoreBridge.MeshDecideAckEnvelope
public typealias MeshProtocolSchemas = SelfwareCoreBridge.MeshProtocolSchemas

public extension MobilePendingApproval {
    /// Canonical SHA-256 digest over `toolName + "\n" + diffOrPreview` (`P0 #3` & `P0 #4`).
    static func computeCanonicalPayloadSha256(
        toolName: String,
        diffOrPreview: String
    ) -> String {
        SovereignLanTranscriptAuthenticator.sha256Hex("\(toolName)\n\(diffOrPreview)")
    }

    /// Validates a server challenge nonce (`>= 16` hex or base64/base64url chars, non-empty).
    static func isValidServerNonce(_ rawNonce: String) -> Bool {
        let trimmed = rawNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.count >= 16, trimmed.count <= 256, trimmed == rawNonce else {
            return false
        }
        return trimmed.allSatisfy { ch in
            ch.isASCII && (ch.isLetter || ch.isNumber || ch == "+" || ch == "/" || ch == "=" || ch == "-" || ch == "_")
        }
    }

    var hasValidCanonicalPayloadSha256: Bool {
        let trimmed = payloadSha256.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.count == 64 else { return false }
        let expected = Self.computeCanonicalPayloadSha256(toolName: toolName, diffOrPreview: diffOrPreview)
        return trimmed.caseInsensitiveCompare(expected) == .orderedSame
    }
}

// MARK: - P0 #4: Resolved-IP Pinned, Zero-Redirect, Mutually Authenticated LAN Control Channel

/// Typed fail-closed errors for `SovereignLanPinningValidator` and `SovereignLanPinnedTransport` (`P0 #4`).
public enum SovereignLanValidationError: Error, LocalizedError, Equatable, Sendable {
    case invalidScheme(String)
    case embeddedCredentialsRejected
    case invalidHostSyntax(String)
    case nonDecimalOrSpoofedHost(String)
    case dnsResolutionEmpty(String)
    case nonPrivateResolvedIp(host: String, ip: String)
    case pinnedUrlConstructionFailed

    public var errorDescription: String? {
        switch self {
        case .invalidScheme(let scheme):
            return "Blocked LAN endpoint: unsupported scheme '\(scheme)' (expected http or https)."
        case .embeddedCredentialsRejected:
            return "Blocked LAN endpoint: embedded user/password credentials in URL are forbidden."
        case .invalidHostSyntax(let host):
            return "Blocked LAN endpoint: malformed host '\(host)'."
        case .nonDecimalOrSpoofedHost(let host):
            return "Blocked LAN endpoint: non-decimal or spoofed host '\(host)'."
        case .dnsResolutionEmpty(let host):
            return "Blocked LAN endpoint: DNS resolution returned zero addresses for '\(host)'."
        case .nonPrivateResolvedIp(let host, let ip):
            return "Blocked LAN endpoint: '\(host)' resolved to non-private address '\(ip)'."
        case .pinnedUrlConstructionFailed:
            return "Blocked LAN endpoint: failed to rewrite request URL to verified literal IP."
        }
    }
}

/// Transport-layer fail-closed errors for authenticated LAN requests (`P0 #2` + `P0 #4`).
public enum SovereignLanTransportError: Error, LocalizedError, Equatable, Sendable {
    case airGapHardLocked
    case validationFailed(SovereignLanValidationError)
    case missingPairedSessionKey
    case missingQrPinnedSession
    case transferBlockedByAirGapPolicy
    case redirectBlocked(Int)
    case non2xxStatus(Int)
    case invalidResponseTranscriptMac
    case tamperedApprovalPayload(String)
    case networkFailure(String)

    public var errorDescription: String? {
        switch self {
        case .airGapHardLocked:
            return "Air-Gap Hard Lock is active (0 B egress)."
        case .validationFailed(let err):
            return err.localizedDescription
        case .missingPairedSessionKey:
            return "Blocked: missing paired mutual session key for LAN authentication."
        case .missingQrPinnedSession:
            return "Blocked: missing active QR-pinned desktop session (pinned desktopPubkeyHex & endpoint required)."
        case .transferBlockedByAirGapPolicy:
            return "Blocked: transfer denied or cancelled by AirGapTransferPolicyController."
        case .redirectBlocked(let code):
            return "Blocked: HTTP redirect (\(code)) is strictly forbidden on LAN control channel."
        case .non2xxStatus(let code):
            return "SERVER REJECTED: desktop LAN daemon returned HTTP \(code)."
        case .invalidResponseTranscriptMac:
            return "SERVER REJECTED: missing or invalid X-Selfware-Transcript-MAC on LAN response."
        case .tamperedApprovalPayload(let id):
            return "Blocked: approval '\(id)' failed server_nonce or payload_sha256 verification."
        case .networkFailure(let detail):
            return "LAN unreachable: \(detail)"
        }
    }
}

/// Verified endpoint connection plan preventing DNS rebinding while preserving HTTPS TLS SNI (`P0 #4` & `P1 #5`).
public struct SovereignPinnedEndpointPlan: Equatable, Sendable {
    public let originalUrl: URL
    public let originalHostHeader: String
    public let verifiedPrimaryIp: String
    public let allVerifiedIps: [String]
    public let pinnedUrl: URL
    public let measuredRemoteIp: String?
    public let tlsPeerCertificateSummary: String?

    public init(
        originalUrl: URL,
        originalHostHeader: String,
        verifiedPrimaryIp: String,
        allVerifiedIps: [String],
        pinnedUrl: URL,
        measuredRemoteIp: String? = nil,
        tlsPeerCertificateSummary: String? = nil
    ) {
        self.originalUrl = originalUrl
        self.originalHostHeader = originalHostHeader
        self.verifiedPrimaryIp = verifiedPrimaryIp
        self.allVerifiedIps = allVerifiedIps
        self.pinnedUrl = pinnedUrl
        self.measuredRemoteIp = measuredRemoteIp
        self.tlsPeerCertificateSummary = tlsPeerCertificateSummary
    }

    public func withConnectionTelemetry(
        measuredRemoteIp: String?,
        tlsPeerCertificateSummary: String?
    ) -> SovereignPinnedEndpointPlan {
        SovereignPinnedEndpointPlan(
            originalUrl: originalUrl,
            originalHostHeader: originalHostHeader,
            verifiedPrimaryIp: measuredRemoteIp ?? verifiedPrimaryIp,
            allVerifiedIps: allVerifiedIps,
            pinnedUrl: pinnedUrl,
            measuredRemoteIp: measuredRemoteIp,
            tlsPeerCertificateSummary: tlsPeerCertificateSummary
        )
    }

    public func makePinnedUrlRequest(
        method: String = "GET",
        body: Data? = nil,
        timeoutSeconds: TimeInterval = 5.0
    ) -> URLRequest {
        var req = URLRequest(url: pinnedUrl, timeoutInterval: timeoutSeconds)
        req.httpMethod = method
        req.httpBody = body
        if pinnedUrl.scheme?.lowercased() != "https" {
            req.setValue(originalHostHeader, forHTTPHeaderField: "Host")
        }
        if body != nil {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        return req
    }
}

/// Dedicated `URLSessionTaskDelegate` that unconditionally blocks ALL HTTP redirects (`P0 #4`),
/// verifies TLS `ServerTrust` against the canonical hostname (`P1 #5`), validates actual socket `remoteAddress`
/// via `URLSessionTaskMetrics` (`P1 #8`), and records blocked `3xx` codes.
public final class NoRedirectUrlSessionDelegate: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    private struct TaskConnectionPolicy {
        let host: String
        let expectedTlsHost: String?
        let authorizedCanonicalIps: Set<String>
    }

    private let lock = NSLock()
    private var blockedStatusByTaskId: [Int: Int] = [:]
    private var connectionPolicyByTaskId: [Int: TaskConnectionPolicy] = [:]
    private var measuredRemoteIpByTaskId: [Int: String] = [:]
    private var tlsPeerSummaryByTaskId: [Int: String] = [:]
    private var peerIpViolationByTaskId: [Int: SovereignLanValidationError] = [:]

    public override init() {
        super.init()
    }

    public func registerAuthorizedPeerIps(
        _ verifiedIps: [String],
        host: String,
        expectedTlsHost: String?,
        forTaskId taskId: Int
    ) {
        let canonicalSet = Set(verifiedIps.compactMap { AirGapNetworkController.canonicalizeIpAddress($0) })
        lock.lock()
        connectionPolicyByTaskId[taskId] = TaskConnectionPolicy(
            host: host,
            expectedTlsHost: expectedTlsHost,
            authorizedCanonicalIps: canonicalSet
        )
        lock.unlock()
    }

    public func consumeTaskConnectionTelemetry(
        forTaskId taskId: Int
    ) -> (measuredRemoteIp: String?, tlsPeerCertificateSummary: String?, peerIpViolation: SovereignLanValidationError?) {
        lock.lock()
        defer { lock.unlock() }
        connectionPolicyByTaskId.removeValue(forKey: taskId)
        let ip = measuredRemoteIpByTaskId.removeValue(forKey: taskId)
        let tls = tlsPeerSummaryByTaskId.removeValue(forKey: taskId)
        let violation = peerIpViolationByTaskId.removeValue(forKey: taskId)
        return (ip, tls, violation)
    }

    public func consumeBlockedRedirectStatus(forTaskId taskId: Int) -> Int? {
        lock.lock()
        defer { lock.unlock() }
        return blockedStatusByTaskId.removeValue(forKey: taskId)
    }

    public func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        didReceive challenge: URLAuthenticationChallenge,
        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
        guard challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust,
              let serverTrust = challenge.protectionSpace.serverTrust
        else {
            completionHandler(.performDefaultHandling, nil)
            return
        }
        lock.lock()
        let policyExpectedHost = connectionPolicyByTaskId[task.taskIdentifier]?.expectedTlsHost
        lock.unlock()

        let canonicalHost = (policyExpectedHost ?? task.originalRequest?.url?.host ?? challenge.protectionSpace.host)
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        guard !canonicalHost.isEmpty else {
            completionHandler(.cancelAuthenticationChallenge, nil)
            return
        }
        let sslPolicy = SecPolicyCreateSSL(true, canonicalHost as CFString)
        SecTrustSetPolicies(serverTrust, sslPolicy)
        var trustErr: CFError?
        if SecTrustEvaluateWithError(serverTrust, &trustErr) {
            if let certSummary = AirGapNetworkController.summarizeTlsPeerTrust(serverTrust) {
                lock.lock()
                tlsPeerSummaryByTaskId[task.taskIdentifier] = certSummary
                lock.unlock()
            }
            completionHandler(.useCredential, URLCredential(trust: serverTrust))
        } else {
            completionHandler(.cancelAuthenticationChallenge, nil)
        }
    }

    public func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        didFinishCollecting metrics: URLSessionTaskMetrics
    ) {
        lock.lock()
        let policy = connectionPolicyByTaskId[task.taskIdentifier]
        lock.unlock()

        let expectedHost = policy?.host ?? task.originalRequest?.url?.host ?? "lan"
        let authorizedIps = policy?.authorizedCanonicalIps ?? Set()

        for tx in metrics.transactionMetrics where tx.resourceFetchType == .networkLoad {
            let isRealSocket = (tx.remoteAddress != nil)
                || (tx.connectEndDate != nil)
                || (tx.localAddress != nil)
                || (tx.remotePort != nil)
            switch AirGapNetworkController.validateConnectedPeerIp(
                remoteAddress: tx.remoteAddress,
                isRealSocketTransaction: isRealSocket,
                authorizedCanonicalIps: authorizedIps,
                requireMeshBoundary: true,
                host: expectedHost
            ) {
            case .success(let measured):
                if let measured {
                    lock.lock()
                    measuredRemoteIpByTaskId[task.taskIdentifier] = measured
                    lock.unlock()
                }
            case .failure(let netErr):
                let badIp: String = {
                    if case .disallowedResolvedIp(_, let ip) = netErr {
                        return ip
                    }
                    return tx.remoteAddress ?? "unverified"
                }()
                lock.lock()
                if peerIpViolationByTaskId[task.taskIdentifier] == nil {
                    peerIpViolationByTaskId[task.taskIdentifier] = .nonPrivateResolvedIp(
                        host: expectedHost,
                        ip: badIp
                    )
                }
                lock.unlock()
            }
        }
    }

    public func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest,
        completionHandler: @escaping (URLRequest?) -> Void
    ) {
        lock.lock()
        blockedStatusByTaskId[task.taskIdentifier] = response.statusCode
        lock.unlock()
        // Hard-block 100% of HTTP redirects (301/302/303/307/308) so a private LAN daemon
        // can never redirect a control request to WAN, cloud IMDS, or an unverified peer.
        completionHandler(nil)
    }
}

/// Lexical + DNS-resolved every-address private LAN validator & IP-pinning planner (`P0 #4`).
public enum SovereignLanPinningValidator {
    public typealias HostAddressResolver = @Sendable (String) throws -> [String]

    /// Default POSIX `getaddrinfo` resolver returning all resolved IPv4 and IPv6 numeric literals.
    public static func posixResolveHostAddresses(_ host: String) throws -> [String] {
        var hints = Darwin.addrinfo()
        hints.ai_family = AF_UNSPEC
        hints.ai_socktype = SOCK_STREAM
        hints.ai_flags = 0

        var res: UnsafeMutablePointer<Darwin.addrinfo>?
        let rc = host.withCString { hostPtr in
            Darwin.getaddrinfo(hostPtr, nil, &hints, &res)
        }
        defer {
            if let res {
                Darwin.freeaddrinfo(res)
            }
        }
        guard rc == 0, let first = res else {
            return []
        }

        var addresses: [String] = []
        var cursor: UnsafeMutablePointer<Darwin.addrinfo>? = first
        while let info = cursor {
            if info.pointee.ai_family == AF_INET, let sa = info.pointee.ai_addr {
                var sin = sa.withMemoryRebound(to: Darwin.sockaddr_in.self, capacity: 1) { $0.pointee }
                var buf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
                if Darwin.inet_ntop(AF_INET, &sin.sin_addr, &buf, socklen_t(INET_ADDRSTRLEN)) != nil {
                    let ip = String(cString: buf)
                    if !addresses.contains(ip) {
                        addresses.append(ip)
                    }
                }
            } else if info.pointee.ai_family == AF_INET6, let sa = info.pointee.ai_addr {
                var sin6 = sa.withMemoryRebound(to: Darwin.sockaddr_in6.self, capacity: 1) { $0.pointee }
                var buf = [CChar](repeating: 0, count: Int(INET6_ADDRSTRLEN))
                if Darwin.inet_ntop(AF_INET6, &sin6.sin6_addr, &buf, socklen_t(INET6_ADDRSTRLEN)) != nil {
                    let ip = String(cString: buf)
                    if !addresses.contains(ip) {
                        addresses.append(ip)
                    }
                }
            }
            cursor = info.pointee.ai_next
        }
        return addresses
    }

    /// Parses a strict canonical 4-octet decimal IPv4 literal (rejecting octal/leading-zero, hex, and `<4` segment forms).
    public static func parseCanonicalDecimalIpv4(_ raw: String) -> (UInt8, UInt8, UInt8, UInt8)? {
        let parts = raw.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 4 else { return nil }
        var octets: [UInt8] = []
        octets.reserveCapacity(4)
        for seg in parts {
            guard !seg.isEmpty, seg.count <= 3,
                  seg.allSatisfy({ $0.isASCII && $0.isNumber })
            else {
                return nil
            }
            if seg.count > 1 && seg.first == "0" {
                return nil
            }
            guard let val = Int(seg), (0...255).contains(val) else {
                return nil
            }
            octets.append(UInt8(val))
        }
        return (octets[0], octets[1], octets[2], octets[3])
    }

    /// Evaluates whether 4 IPv4 octets are strictly Loopback (`127.0.0.0/8`), RFC-1918 (`10/8`, `172.16/12`, `192.168/16`),
    /// or Tailscale CGNAT (`100.64.0.0/10` **excluding** `100.100.100.200`).
    public static func isAllowedIpv4Octets(_ b0: UInt8, _ b1: UInt8, _ b2: UInt8, _ b3: UInt8) -> Bool {
        if b0 == 127 {
            return true
        }
        if b0 == 10 {
            return true
        }
        if b0 == 172 && (16...31).contains(b1) {
            return true
        }
        if b0 == 192 && b1 == 168 {
            return true
        }
        if b0 == 100 && (64...127).contains(b1) {
            if b1 == 100 && b2 == 100 && b3 == 200 {
                return false
            }
            return true
        }
        return false
    }

    /// Returns `true` iff `rawIp` is a canonical IPv4 or IPv6 literal strictly inside Loopback, RFC-1918,
    /// IPv6 Unique-Local (`fc00::/7`) / Link-Local (`fe80::/10`), or Tailscale CGNAT (`100.64.0.0/10` \ `100.100.100.200`).
    public static func isAllowedSovereignLanIpLiteral(_ rawIp: String) -> Bool {
        var trimmed = rawIp.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.hasPrefix("[") && trimmed.hasSuffix("]") {
            trimmed = String(trimmed.dropFirst().dropLast())
        }
        guard !trimmed.isEmpty else { return false }

        if !trimmed.contains(":") {
            guard let (b0, b1, b2, b3) = parseCanonicalDecimalIpv4(trimmed) else {
                return false
            }
            return isAllowedIpv4Octets(b0, b1, b2, b3)
        }

        let withoutZone = trimmed.split(separator: "%", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init) ?? trimmed
        guard !withoutZone.isEmpty else { return false }

        var addr6 = Darwin.in6_addr()
        let ok = withoutZone.withCString { ptr in
            Darwin.inet_pton(AF_INET6, ptr, &addr6)
        }
        guard ok == 1 else { return false }

        let bytes: [UInt8] = withUnsafeBytes(of: &addr6) { Array($0) }
        guard bytes.count == 16 else { return false }

        if bytes.allSatisfy({ $0 == 0 }) {
            return false
        }
        if bytes[0..<15].allSatisfy({ $0 == 0 }) && bytes[15] == 1 {
            return true
        }
        if bytes[0..<10].allSatisfy({ $0 == 0 }) && bytes[10] == 0xFF && bytes[11] == 0xFF {
            return isAllowedIpv4Octets(bytes[12], bytes[13], bytes[14], bytes[15])
        }
        if bytes[0..<12].allSatisfy({ $0 == 0 }) {
            return false
        }
        if bytes[0] == 0x00 && bytes[1] == 0x64 && bytes[2] == 0xFF && bytes[3] == 0x9B {
            return false
        }
        if (bytes[0] & 0xFE) == 0xFC {
            return true
        }
        if bytes[0] == 0xFE && (bytes[1] & 0xC0) == 0x80 {
            return true
        }
        return false
    }

    /// Validates URL scheme, credentials, and host syntax before DNS resolution (`P0 #4`).
    public static func validateLexicalUrl(_ url: URL) -> Result<String, SovereignLanValidationError> {
        guard let components = URLComponents(url: url, resolvingAgainstBaseURL: false) else {
            return .failure(.invalidHostSyntax(url.absoluteString))
        }
        guard let scheme = components.scheme?.lowercased(), scheme == "http" || scheme == "https" else {
            return .failure(.invalidScheme(components.scheme ?? ""))
        }
        if url.user != nil || url.password != nil || components.user != nil || components.password != nil {
            return .failure(.embeddedCredentialsRejected)
        }
        if url.absoluteString.contains("@") {
            let beforePath = url.absoluteString.components(separatedBy: "//").dropFirst().first?.components(separatedBy: "/").first ?? ""
            if beforePath.contains("@") {
                return .failure(.embeddedCredentialsRejected)
            }
        }

        guard var host = components.host?.lowercased(), !host.isEmpty else {
            return .failure(.invalidHostSyntax(""))
        }
        if host.hasPrefix("[") && host.hasSuffix("]") {
            host = String(host.dropFirst().dropLast())
        }
        guard !host.isEmpty,
              !host.hasPrefix("."),
              !host.hasSuffix("."),
              !host.contains(".."),
              !host.contains(where: { $0.isWhitespace || $0.isNewline })
        else {
            return .failure(.invalidHostSyntax(host))
        }

        if host.contains(":") {
            guard isAllowedSovereignLanIpLiteral(host) else {
                return .failure(.nonPrivateResolvedIp(host: host, ip: host))
            }
            return .success(host)
        }

        let labels = host.split(separator: ".", omittingEmptySubsequences: false)
        if labels.contains(where: { $0.isEmpty }) {
            return .failure(.invalidHostSyntax(host))
        }

        let looksNumericOrHexDotted = labels.allSatisfy { seg in
            seg.allSatisfy({ $0.isASCII && $0.isNumber })
                || seg.lowercased().hasPrefix("0x")
        }
        if looksNumericOrHexDotted {
            guard parseCanonicalDecimalIpv4(host) != nil else {
                return .failure(.nonDecimalOrSpoofedHost(host))
            }
            guard isAllowedSovereignLanIpLiteral(host) else {
                return .failure(.nonPrivateResolvedIp(host: host, ip: host))
            }
            return .success(host)
        }

        if labels.count >= 4 {
            let firstFourNumeric = labels.prefix(4).allSatisfy { seg in
                !seg.isEmpty && seg.allSatisfy({ $0.isASCII && $0.isNumber })
            }
            if firstFourNumeric {
                return .failure(.nonDecimalOrSpoofedHost(host))
            }
        }

        let allowedHostname =
            host == "localhost"
            || host.hasSuffix(".local")
            || host.hasSuffix(".lan")
            || host.hasSuffix(".ts.net")
        guard allowedHostname else {
            return .failure(.nonDecimalOrSpoofedHost(host))
        }

        return .success(host)
    }

    /// Resolves `url.host`, verifies **EVERY** resolved IPv4/IPv6 address is strictly inside the private LAN
    /// allowlist, and returns a literal-IP-pinned `SovereignPinnedEndpointPlan` (`P0 #4`).
    public static func validateAndResolve(
        url: URL,
        resolver: HostAddressResolver? = nil
    ) -> Result<SovereignPinnedEndpointPlan, SovereignLanValidationError> {
        let host: String
        switch validateLexicalUrl(url) {
        case .success(let cleanHost):
            host = cleanHost
        case .failure(let err):
            return .failure(err)
        }

        let resolvedIps: [String]
        if host.contains(":") || parseCanonicalDecimalIpv4(host) != nil {
            resolvedIps = [host]
        } else {
            let resolveFn = resolver ?? posixResolveHostAddresses
            let lookedUp = (try? resolveFn(host)) ?? []
            resolvedIps = lookedUp.map { ip in
                var s = ip.trimmingCharacters(in: .whitespacesAndNewlines)
                if s.hasPrefix("[") && s.hasSuffix("]") {
                    s = String(s.dropFirst().dropLast())
                }
                return s
            }
        }

        guard !resolvedIps.isEmpty else {
            return .failure(.dnsResolutionEmpty(host))
        }

        for candidateIp in resolvedIps {
            if !isAllowedSovereignLanIpLiteral(candidateIp) {
                return .failure(.nonPrivateResolvedIp(host: host, ip: candidateIp))
            }
        }

        let primaryIp = resolvedIps[0]
        guard var components = URLComponents(url: url, resolvingAgainstBaseURL: false) else {
            return .failure(.pinnedUrlConstructionFailed)
        }
        let originalHostHeader: String = {
            let bracketedHost = host.contains(":") ? "[\(host)]" : host
            if let port = components.port {
                return "\(bracketedHost):\(port)"
            }
            return bracketedHost
        }()

        let isDirectIpLiteral = host.contains(":") || parseCanonicalDecimalIpv4(host) != nil
        if components.scheme?.lowercased() == "https" && !isDirectIpLiteral {
            // P1 #5: Preserve canonical HTTPS hostname so TLS SNI and X.509 certificate hostname verification remain intact.
            components.host = host
        } else if primaryIp.contains(":") {
            let strippedZone = primaryIp.split(separator: "%", maxSplits: 1).first.map(String.init) ?? primaryIp
            components.percentEncodedHost = "[\(strippedZone)]"
        } else {
            components.host = primaryIp
        }

        guard let pinnedUrl = components.url else {
            return .failure(.pinnedUrlConstructionFailed)
        }

        return .success(
            SovereignPinnedEndpointPlan(
                originalUrl: url,
                originalHostHeader: originalHostHeader,
                verifiedPrimaryIp: primaryIp,
                allVerifiedIps: resolvedIps,
                pinnedUrl: pinnedUrl
            )
        )
    }
}

/// Mutual request/response HMAC-SHA256 transcript authenticator for `/api/mesh/approvals`,
/// `/api/mesh/approvals/{id}/decide`, and `/api/mesh/pair` (`P0 #4`).
public enum SovereignLanTranscriptAuthenticator {
    public static let timestampHeader = "X-Selfware-Timestamp"
    public static let nonceHeader = "X-Selfware-Nonce"
    public static let macHeader = "X-Selfware-Transcript-MAC"

    public static func sha256Hex(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    public static func sha256Hex(_ utf8: String) -> String {
        sha256Hex(Data(utf8.utf8))
    }

    public static func generateNonceHex(byteCount: Int = 16) -> String {
        var bytes = [UInt8](repeating: 0, count: max(16, byteCount))
        _ = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
        return bytes.map { String(format: "%02x", $0) }.joined()
    }

    public static func canonicalTranscript(
        method: String,
        path: String,
        nonce: String,
        body: Data,
        approvalId: String? = nil,
        decision: String? = nil
    ) -> Data {
        let bodyHash = sha256Hex(body)
        let text: String
        if let approvalId, let decision {
            text = "\(method.uppercased())\n\(path)\n\(approvalId)\n\(nonce)\n\(decision)\n\(bodyHash)"
        } else {
            text = "\(method.uppercased())\n\(path)\n\(nonce)\n\(bodyHash)"
        }
        return Data(text.utf8)
    }

    public static func computeTranscriptMacHex(
        secret: Data,
        method: String,
        path: String,
        nonce: String,
        body: Data,
        approvalId: String? = nil,
        decision: String? = nil
    ) -> String {
        let transcript = canonicalTranscript(
            method: method,
            path: path,
            nonce: nonce,
            body: body,
            approvalId: approvalId,
            decision: decision
        )
        let mac = HMAC<SHA256>.authenticationCode(for: transcript, using: SymmetricKey(data: secret))
        return Data(mac).map { String(format: "%02x", $0) }.joined()
    }

    public static func attachAuthenticatedHeaders(
        to request: inout URLRequest,
        secret: Data,
        nonce: String,
        timestampMs: UInt64 = UInt64(Date().timeIntervalSince1970 * 1000.0),
        approvalId: String? = nil,
        decision: String? = nil
    ) {
        let method = request.httpMethod ?? "GET"
        let path = request.url?.path.isEmpty == false ? (request.url?.path ?? "/") : "/"
        let body = request.httpBody ?? Data()
        let macHex = computeTranscriptMacHex(
            secret: secret,
            method: method,
            path: path,
            nonce: nonce,
            body: body,
            approvalId: approvalId,
            decision: decision
        )
        request.setValue(String(timestampMs), forHTTPHeaderField: timestampHeader)
        request.setValue(nonce, forHTTPHeaderField: nonceHeader)
        request.setValue(macHex, forHTTPHeaderField: macHeader)
    }

    public static func verifyAuthenticatedResponse(
        response: HTTPURLResponse,
        body: Data,
        secret: Data,
        expectedMethod: String,
        expectedPath: String,
        expectedNonce: String,
        approvalId: String? = nil,
        decision: String? = nil
    ) -> Bool {
        guard secret.count >= 16 else { return false }
        guard let tsRaw = response.value(forHTTPHeaderField: timestampHeader)?
            .trimmingCharacters(in: .whitespacesAndNewlines),
            !tsRaw.isEmpty,
            UInt64(tsRaw) != nil
        else {
            return false
        }
        guard let echoedNonce = response.value(forHTTPHeaderField: nonceHeader)?
            .trimmingCharacters(in: .whitespacesAndNewlines),
            echoedNonce == expectedNonce
        else {
            return false
        }
        guard let rawMacHex = response.value(forHTTPHeaderField: macHeader)?
            .trimmingCharacters(in: .whitespacesAndNewlines),
            rawMacHex.count == 64,
            let candidateMacBytes = hexDecode(rawMacHex)
        else {
            return false
        }

        let key = SymmetricKey(data: secret)
        if let approvalId, let decision {
            let decisionBound = canonicalTranscript(
                method: expectedMethod,
                path: expectedPath,
                nonce: expectedNonce,
                body: body,
                approvalId: approvalId,
                decision: decision
            )
            if HMAC<SHA256>.isValidAuthenticationCode(candidateMacBytes, authenticating: decisionBound, using: key) {
                return true
            }
        }
        let standardTranscript = canonicalTranscript(
            method: expectedMethod,
            path: expectedPath,
            nonce: expectedNonce,
            body: body
        )
        return HMAC<SHA256>.isValidAuthenticationCode(candidateMacBytes, authenticating: standardTranscript, using: key)
    }

    private static func hexDecode(_ hex: String) -> Data? {
        guard hex.count % 2 == 0 else { return nil }
        var out = Data(capacity: hex.count / 2)
        var idx = hex.startIndex
        while idx < hex.endIndex {
            let next = hex.index(idx, offsetBy: 2)
            guard let byte = UInt8(hex[idx..<next], radix: 16) else { return nil }
            out.append(byte)
            idx = next
        }
        return out
    }
}

/// Zero-redirect, IP-pinned, `AirGapTransferPolicyController`-registered LAN HTTP executor (`P0 #2` & `P0 #4`).
public final class SovereignLanPinnedTransport: @unchecked Sendable {
    public let transferPolicy: AirGapTransferPolicyController
    public let resolver: SovereignLanPinningValidator.HostAddressResolver?
    public let protocolClasses: [AnyClass]?

    private let noRedirectDelegate = NoRedirectUrlSessionDelegate()

    public init(
        transferPolicy: AirGapTransferPolicyController = .shared,
        resolver: SovereignLanPinningValidator.HostAddressResolver? = nil,
        protocolClasses: [AnyClass]? = nil
    ) {
        self.transferPolicy = transferPolicy
        self.resolver = resolver
        self.protocolClasses = protocolClasses
    }

    public func executeAuthenticatedRequest(
        url: URL,
        method: String,
        body: Data? = nil,
        sessionSecret: Data,
        nonce: String,
        timestampMs: UInt64 = UInt64(Date().timeIntervalSince1970 * 1000.0),
        extraHeaders: [String: String] = [:],
        approvalId: String? = nil,
        decision: String? = nil,
        timeoutSeconds: TimeInterval = 5.0
    ) async -> Result<(data: Data, response: HTTPURLResponse, plan: SovereignPinnedEndpointPlan), SovereignLanTransportError> {
        guard !transferPolicy.airGapHardLocked else {
            return .failure(.airGapHardLocked)
        }
        guard transferPolicy.canAuthorize(purpose: .sovereignLanControl, url: url) else {
            return .failure(.transferBlockedByAirGapPolicy)
        }
        guard sessionSecret.count >= 16 else {
            return .failure(.missingPairedSessionKey)
        }

        let plan: SovereignPinnedEndpointPlan
        switch SovereignLanPinningValidator.validateAndResolve(url: url, resolver: resolver) {
        case .success(let verifiedPlan):
            plan = verifiedPlan
        case .failure(let err):
            return .failure(.validationFailed(err))
        }

        let expectedPath = url.path.isEmpty ? "/" : url.path
        var request = plan.makePinnedUrlRequest(method: method, body: body, timeoutSeconds: timeoutSeconds)
        for (headerKey, headerVal) in extraHeaders {
            request.setValue(headerVal, forHTTPHeaderField: headerKey)
        }
        SovereignLanTranscriptAuthenticator.attachAuthenticatedHeaders(
            to: &request,
            secret: sessionSecret,
            nonce: nonce,
            timestampMs: timestampMs,
            approvalId: approvalId,
            decision: decision
        )

        let config = URLSessionConfiguration.ephemeral
        config.waitsForConnectivity = false
        config.timeoutIntervalForRequest = timeoutSeconds
        config.httpShouldSetCookies = false
        config.httpCookieAcceptPolicy = .never
        config.urlCache = nil
        config.connectionProxyDictionary = [:]
        let schemeLower = url.scheme?.lowercased() ?? ""
        let isHttps = (schemeLower == "https")
        if let protocolClasses {
            config.protocolClasses = protocolClasses
        } else if (schemeLower == "https" || schemeLower == "http"),
                  let cleanHost = url.host?.trimmingCharacters(in: CharacterSet(charactersIn: "[] ")).lowercased(),
                  !cleanHost.isEmpty
        {
            config.protocolClasses = [SovereignIpPinnedHttpsURLProtocol.self]
            let port: UInt16 = {
                if let p = url.port, p > 0, p <= 65535 {
                    return UInt16(p)
                }
                return isHttps ? 443 : 80
            }()
            let authorizedIps = Set(plan.allVerifiedIps.compactMap { AirGapNetworkController.canonicalizeIpAddress($0) })
            SovereignIpPinnedHttpsURLProtocol.pin(
                &request,
                validatedIp: plan.verifiedPrimaryIp,
                authorizedCanonicalIps: authorizedIps,
                originalHostname: cleanHost,
                port: port,
                useTls: isHttps,
                requireMeshBoundary: true,
                allowRedirects: false,
                enforceGlobalHardLock: transferPolicy === AirGapTransferPolicyController.shared,
                isHardLockedCheck: { [weak policy = self.transferPolicy] in
                    policy?.airGapHardLocked ?? true
                }
            )
        }
        let ownerKey = "SovereignLanTransport.\(UUID().uuidString)"
        let session = URLSession(configuration: config, delegate: noRedirectDelegate, delegateQueue: nil)
        transferPolicy.registerSession(session, ownerKey: ownerKey)
        defer {
            transferPolicy.unregisterSession(ownerKey: ownerKey)
            session.finishTasksAndInvalidate()
        }

        typealias TransportOutcome = Result<(data: Data, response: HTTPURLResponse, plan: SovereignPinnedEndpointPlan), SovereignLanTransportError>

        final class TaskContinuationBox: @unchecked Sendable {
            private let lock = NSLock()
            private var token: UUID?
            private var taskId: Int = -1
            private var didResume = false
            private let continuation: CheckedContinuation<TransportOutcome, Never>

            init(continuation: CheckedContinuation<TransportOutcome, Never>) {
                self.continuation = continuation
            }

            func setRegistration(token: UUID, taskId: Int) {
                lock.lock()
                self.token = token
                self.taskId = taskId
                lock.unlock()
            }

            func snapshotRegistration() -> (token: UUID?, taskId: Int) {
                lock.lock()
                defer { lock.unlock() }
                return (token, taskId)
            }

            func resumeOnce(_ result: TransportOutcome) {
                lock.lock()
                if didResume {
                    lock.unlock()
                    return
                }
                didResume = true
                lock.unlock()
                continuation.resume(returning: result)
            }
        }

        return await withCheckedContinuation { continuation in
            let box = TaskContinuationBox(continuation: continuation)
            let delegate = self.noRedirectDelegate
            let expectedTlsHost: String? = (url.scheme?.lowercased() == "https")
                ? url.host?.trimmingCharacters(in: CharacterSet(charactersIn: "[] ")).lowercased()
                : nil
            let originalHostLabel = url.host?.trimmingCharacters(in: CharacterSet(charactersIn: "[] ")).lowercased() ?? "lan"

            let task = session.dataTask(with: request) { [transferPolicy] data, response, error in
                let registration = box.snapshotRegistration()
                transferPolicy.completeTransfer(registration.token)
                let connTelemetry = registration.taskId >= 0
                    ? delegate.consumeTaskConnectionTelemetry(forTaskId: registration.taskId)
                    : (measuredRemoteIp: nil, tlsPeerCertificateSummary: nil, peerIpViolation: nil)

                if registration.taskId >= 0,
                   let blockedCode = delegate.consumeBlockedRedirectStatus(forTaskId: registration.taskId)
                {
                    box.resumeOnce(.failure(.redirectBlocked(blockedCode)))
                    return
                }
                if let ipViolation = connTelemetry.peerIpViolation {
                    box.resumeOnce(.failure(.validationFailed(ipViolation)))
                    return
                }
                if let error {
                    let nsError = error as NSError
                    if nsError.code == NSURLErrorCancelled {
                        box.resumeOnce(.failure(.transferBlockedByAirGapPolicy))
                    } else {
                        box.resumeOnce(.failure(.networkFailure(error.localizedDescription)))
                    }
                    return
                }
                guard let http = response as? HTTPURLResponse else {
                    box.resumeOnce(.failure(.networkFailure("Missing HTTP response.")))
                    return
                }
                if (300..<400).contains(http.statusCode) {
                    box.resumeOnce(.failure(.redirectBlocked(http.statusCode)))
                    return
                }
                guard (200..<300).contains(http.statusCode) else {
                    box.resumeOnce(.failure(.non2xxStatus(http.statusCode)))
                    return
                }
                let payload = data ?? Data()
                let macValid = SovereignLanTranscriptAuthenticator.verifyAuthenticatedResponse(
                    response: http,
                    body: payload,
                    secret: sessionSecret,
                    expectedMethod: method,
                    expectedPath: expectedPath,
                    expectedNonce: nonce,
                    approvalId: approvalId,
                    decision: decision
                )
                guard macValid else {
                    box.resumeOnce(.failure(.invalidResponseTranscriptMac))
                    return
                }
                let pinnedHeaderIp = http.value(forHTTPHeaderField: SovereignIpPinnedHttpsURLProtocol.pinnedIpResponseHeader)?
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                let resolvedMeasuredIp = (pinnedHeaderIp?.isEmpty == false)
                    ? pinnedHeaderIp
                    : connTelemetry.measuredRemoteIp
                let enrichedPlan = plan.withConnectionTelemetry(
                    measuredRemoteIp: resolvedMeasuredIp,
                    tlsPeerCertificateSummary: connTelemetry.tlsPeerCertificateSummary
                )
                box.resumeOnce(.success((payload, http, enrichedPlan)))
            }

            delegate.registerAuthorizedPeerIps(
                plan.allVerifiedIps,
                host: originalHostLabel,
                expectedTlsHost: expectedTlsHost,
                forTaskId: task.taskIdentifier
            )

            guard let token = transferPolicy.registerTransfer(
                task: task,
                purpose: .sovereignLanControl,
                url: plan.pinnedUrl,
                session: session,
                ownerKey: ownerKey
            ) else {
                _ = delegate.consumeTaskConnectionTelemetry(forTaskId: task.taskIdentifier)
                box.resumeOnce(.failure(.transferBlockedByAirGapPolicy))
                task.cancel()
                return
            }
            box.setRegistration(token: token, taskId: task.taskIdentifier)
            task.resume()
        }
    }
}

// MARK: - P0 #3: Hardware-Backed Remote Approval Attestation & Control Plane Models

/// Hardware-backed cryptographic approval assertion (`P0 #3`).
/// Rejects software-supplied biometric seeds, `hardwareBacked == false`, or invalid P-256 signatures.
public struct HardwareApprovalAssertion: Equatable, Sendable, Codable {
    public let signatureBase64: String
    public let publicKeyBase64: String
    public let nonce: String
    public let payloadSha256: String
    public let hardwareBacked: Bool
    public let injectedSoftwareSeed: Bool

    public init(
        signatureBase64: String,
        publicKeyBase64: String,
        nonce: String,
        payloadSha256: String,
        hardwareBacked: Bool,
        injectedSoftwareSeed: Bool = false
    ) {
        self.signatureBase64 = signatureBase64
        self.publicKeyBase64 = publicKeyBase64
        self.nonce = nonce
        self.payloadSha256 = payloadSha256
        self.hardwareBacked = hardwareBacked
        self.injectedSoftwareSeed = injectedSoftwareSeed
    }

    public static func canonicalChallengeMessage(
        approvalId: String,
        decision: String,
        nonce: String,
        payloadSha256: String,
        modifyNote: String?
    ) -> Data {
        let note = modifyNote?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let text = "selfware-remote-approval-v1\n\(approvalId)\n\(decision)\n\(nonce)\n\(payloadSha256.lowercased())\n\(note)"
        return Data(text.utf8)
    }
}

/// Hardware Secure Enclave / Keychain ECDSA P-256 signer & cryptographic assertion verifier (`P0 #3`).
public enum HardwareApprovalKeyProvider {
    public static let keyTag = "design.selfware.substrate.approval.se.v1"

    public static func verifyAssertion(
        _ assertion: HardwareApprovalAssertion,
        approval: MobilePendingApproval,
        decision: String,
        modifyNote: String?
    ) -> Bool {
        guard assertion.hardwareBacked,
              !assertion.injectedSoftwareSeed,
              !assertion.signatureBase64.isEmpty,
              !assertion.publicKeyBase64.isEmpty,
              assertion.nonce == approval.serverNonce,
              assertion.payloadSha256.lowercased() == approval.payloadSha256.lowercased()
        else {
            return false
        }
        guard let pubData = Data(base64Encoded: assertion.publicKeyBase64),
              let sigData = Data(base64Encoded: assertion.signatureBase64),
              let publicKey = try? P256.Signing.PublicKey(x963Representation: pubData),
              let signature = try? P256.Signing.ECDSASignature(derRepresentation: sigData)
        else {
            return false
        }
        let challenge = HardwareApprovalAssertion.canonicalChallengeMessage(
            approvalId: approval.approvalId,
            decision: decision,
            nonce: approval.serverNonce,
            payloadSha256: approval.payloadSha256,
            modifyNote: modifyNote
        )
        return publicKey.isValidSignature(signature, for: challenge)
    }

    public static func signWithSecureEnclave(
        approval: MobilePendingApproval,
        decision: String,
        modifyNote: String?
    ) -> HardwareApprovalAssertion? {
        guard !approval.isLocalPreview,
              MobilePendingApproval.isValidServerNonce(approval.serverNonce),
              approval.hasValidCanonicalPayloadSha256
        else {
            return nil
        }
        guard let privateKey = loadOrCreateSecureEnclaveKey(),
              let publicKey = SecKeyCopyPublicKey(privateKey),
              let pubExternal = SecKeyCopyExternalRepresentation(publicKey, nil) as Data?
        else {
            return nil
        }

        let challenge = HardwareApprovalAssertion.canonicalChallengeMessage(
            approvalId: approval.approvalId,
            decision: decision,
            nonce: approval.serverNonce,
            payloadSha256: approval.payloadSha256,
            modifyNote: modifyNote
        )
        var cfError: Unmanaged<CFError>?
        guard let sigCf = SecKeyCreateSignature(
            privateKey,
            .ecdsaSignatureMessageX962SHA256,
            challenge as CFData,
            &cfError
        ) as Data? else {
            return nil
        }

        return HardwareApprovalAssertion(
            signatureBase64: sigCf.base64EncodedString(),
            publicKeyBase64: pubExternal.base64EncodedString(),
            nonce: approval.serverNonce,
            payloadSha256: approval.payloadSha256,
            hardwareBacked: true,
            injectedSoftwareSeed: false
        )
    }

    private static func loadOrCreateSecureEnclaveKey() -> SecKey? {
        let tagData = Data(keyTag.utf8)
        let query: [String: Any] = [
            kSecClass as String: kSecClassKey,
            kSecAttrApplicationTag as String: tagData,
            kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
            kSecAttrTokenID as String: kSecAttrTokenIDSecureEnclave,
            kSecReturnRef as String: true,
        ]
        var existing: CFTypeRef?
        if SecItemCopyMatching(query as CFDictionary, &existing) == errSecSuccess,
           let existing
        {
            return (existing as! SecKey)
        }

        var accessError: Unmanaged<CFError>?
        guard let access = SecAccessControlCreateWithFlags(
            nil,
            kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly,
            [.privateKeyUsage, .biometryCurrentSet],
            &accessError
        ) else {
            return nil
        }

        let attrs: [String: Any] = [
            kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
            kSecAttrKeySizeInBits as String: 256,
            kSecAttrTokenID as String: kSecAttrTokenIDSecureEnclave,
            kSecPrivateKeyAttrs as String: [
                kSecAttrIsPermanent as String: true,
                kSecAttrApplicationTag as String: tagData,
                kSecAttrAccessControl as String: access,
            ],
        ]
        var createError: Unmanaged<CFError>?
        return SecKeyCreateRandomKey(attrs as CFDictionary, &createError)
    }
}

// MARK: - Control Plane Domain Models

/// Selfware's 4 canonical execution modes with distinct semantic risk colors.
public enum ExecutionMode: String, CaseIterable, Identifiable, Sendable {
    case askFirst = "Ask-First"
    case autoEdit = "Auto-Edit"
    case safe = "Safe"
    case yolo = "YOLO"

    public var id: String { rawValue }

    public var riskSummary: String {
        switch self {
        case .askFirst: return "Confirms shell, file writes & path guards"
        case .autoEdit: return "Auto-applies file edits; confirms commands"
        case .safe: return "Read-only inspection & dry-run planning"
        case .yolo: return "Autonomous loop (remote YOLO still blocked 403)"
        }
    }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .askFirst: return .info
        case .autoEdit: return .verified
        case .safe: return .partial
        case .yolo: return .blocked
        }
    }

    public var color: Color {
        switch self {
        case .askFirst: return SelfwarePalette.stateRunning
        case .autoEdit: return SelfwarePalette.stateVerified
        case .safe: return SelfwarePalette.stateApproval
        case .yolo: return SelfwarePalette.stateGuardrail
        }
    }
}

/// Multi-agent swarm worker role filter tabs.
public enum SwarmWorkerRole: String, CaseIterable, Identifiable, Sendable {
    case all = "All"
    case architect = "Architect"
    case coder = "Coder"
    case tester = "Tester"
    case reviewer = "Reviewer"

    public var id: String { rawValue }
}

/// Semantic tool/step state aligned to Selfware's OLED palette.
public enum TraceStepState: String, Sendable, Equatable {
    case running = "RUNNING"
    case approval = "NEEDS APPROVAL"
    case verified = "VERIFIED"
    case partial = "PARTIAL"
    case guardrail = "GUARDRAIL"

    public var color: Color {
        switch self {
        case .running: return SelfwarePalette.stateRunning
        case .approval, .partial: return SelfwarePalette.stateApproval
        case .verified: return SelfwarePalette.stateVerified
        case .guardrail: return SelfwarePalette.stateGuardrail
        }
    }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .running: return .info
        case .approval, .partial: return .partial
        case .verified: return .verified
        case .guardrail: return .blocked
        }
    }
}

/// Collapsible Plan -> Do -> Verify -> Reflect agent trace card.
public struct PdvrTraceCardModel: Identifiable, Equatable, Sendable {
    public let id: String
    public let stepLabel: String
    public let title: String
    public let role: SwarmWorkerRole
    public let state: TraceStepState
    public let filePath: String
    public let durationMs: Int
    public let tokensUsed: Int
    public let plan: String
    public let action: String
    public let verify: String
    public let reflect: String

    public init(
        id: String,
        stepLabel: String,
        title: String,
        role: SwarmWorkerRole,
        state: TraceStepState,
        filePath: String,
        durationMs: Int,
        tokensUsed: Int,
        plan: String,
        action: String,
        verify: String,
        reflect: String
    ) {
        self.id = id
        self.stepLabel = stepLabel
        self.title = title
        self.role = role
        self.state = state
        self.filePath = filePath
        self.durationMs = durationMs
        self.tokensUsed = tokensUsed
        self.plan = plan
        self.action = action
        self.verify = verify
        self.reflect = reflect
    }
}

/// Transactional remote approval submission state (`P0 #3`).
public enum ApprovalSubmissionState: String, Equatable, Sendable {
    case pending = "PENDING"
    case submitting = "SUBMITTING"
    case verifiedAccepted = "VERIFIED ACCEPTED"
    case reconciled = "RECONCILED"
    case signingBlocked = "SIGNING BLOCKED"
    case serverRejected = "SERVER REJECTED"
}

/// Structured outcome of a remote approval decision attempt (`P0 #3`).
public enum ApprovalDecisionOutcome: Equatable, Sendable {
    case verifiedAccepted(receipt: String)
    case reconciled(receipt: String)
    case previewSandboxSimulated(receipt: String)
    case blockedPreviewCardInLiveQueue
    case blockedAirGapLocked
    case blockedInvalidChallenge(reason: String)
    case blockedSigningFailed(reason: String)
    case rejectedByServer(reason: String)
}

/// Per-`nodeId` `ThisDeviceOnly` Keychain store (`kSecAttrSynchronizable = false`, `SecItemUpdate`-or-add)
/// for `pairedSessionSecret` persistence across app relaunches (`P1 #7`).
public struct PairedSessionSecretKeychainStore: Sendable {
    public static let defaultService = "design.selfware.substrate.mesh.paired-session-secret.v1"
    public let service: String

    public init(service: String = PairedSessionSecretKeychainStore.defaultService) {
        self.service = service
    }

    @discardableResult
    public func saveSecret(_ secret: Data, forNodeId nodeId: String) -> Bool {
        let trimmedId = nodeId.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard secret.count >= 16, !trimmedId.isEmpty else {
            return false
        }
        let matchQuery: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: trimmedId,
            kSecAttrSynchronizable as String: false,
        ]
        let updateAttrs: [String: Any] = [
            kSecValueData as String: secret,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
        ]
        let updateStatus = SecItemUpdate(matchQuery as CFDictionary, updateAttrs as CFDictionary)
        let writeStatus: OSStatus
        if updateStatus == errSecItemNotFound {
            var addQuery = matchQuery
            addQuery[kSecValueData as String] = secret
            addQuery[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            writeStatus = SecItemAdd(addQuery as CFDictionary, nil)
        } else {
            writeStatus = updateStatus
        }
        guard writeStatus == errSecSuccess else {
            return false
        }
        return loadSecret(forNodeId: trimmedId) == secret
    }

    public func loadSecret(forNodeId nodeId: String) -> Data? {
        let trimmedId = nodeId.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !trimmedId.isEmpty else { return nil }
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: trimmedId,
            kSecAttrSynchronizable as String: false,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        guard status == errSecSuccess, let data = item as? Data, data.count >= 16 else {
            return nil
        }
        return data
    }

    public func deleteSecret(forNodeId nodeId: String) {
        let trimmedId = nodeId.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !trimmedId.isEmpty else { return }
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: trimmedId,
            kSecAttrSynchronizable as String: false,
        ]
        _ = SecItemDelete(query as CFDictionary)
    }

    public func deleteAllSecrets() {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrSynchronizable as String: false,
        ]
        _ = SecItemDelete(query as CFDictionary)
    }
}

/// Checkpoint entry for Frost Recovery (`selfware resume` / local encrypted vault rollback).
public struct FrostCheckpointEntry: Identifiable, Equatable, Sendable {
    public let id: String
    public let label: String
    public let timestamp: String
    public let state: TraceStepState
    public let appId: String?

    public init(
        id: String,
        label: String,
        timestamp: String,
        state: TraceStepState,
        appId: String? = nil
    ) {
        self.id = id
        self.label = label
        self.timestamp = timestamp
        self.state = state
        self.appId = appId
    }
}

/// Secret-free metadata summary of a verified QR-pinned desktop LAN node (`P1-2`).
/// Persisted in `UserDefaults` for multi-node switching (e.g., workstation + laptop) without storing session keys or tokens.
public struct PairedDesktopNodeSummary: Identifiable, Equatable, Sendable, Codable {
    public let id: String
    public var displayName: String
    public let endpoint: String
    public let desktopPubkeyHex: String
    public let desktopFingerprintHex: String
    public let deviceId: String
    public var lastVerifiedAtUnixMs: UInt64

    private enum CodingKeys: String, CodingKey {
        case id
        case displayName
        case endpoint
        case desktopPubkeyHex
        case desktopFingerprintHex
        case deviceId
        case lastVerifiedAtUnixMs
    }

    public init(
        id: String? = nil,
        displayName: String? = nil,
        endpoint: String,
        desktopPubkeyHex: String,
        desktopFingerprintHex: String? = nil,
        deviceId: String = "ios-selfware-mobile",
        lastVerifiedAtUnixMs: UInt64 = UInt64(Date().timeIntervalSince1970 * 1000)
    ) {
        let cleanEndpoint = Self.sanitizeMetadataEndpoint(endpoint)
        let cleanPk = desktopPubkeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let computedFp: String = {
            if let pkBytes = MeshHexCodec.decodeHex(cleanPk), pkBytes.count == 32 {
                return String(SovereignLanTranscriptAuthenticator.sha256Hex(pkBytes).prefix(16))
            }
            return (desktopFingerprintHex ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        }()
        let resolvedFp: String = {
            let candidate = (desktopFingerprintHex ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            if !computedFp.isEmpty {
                return computedFp
            }
            return String(candidate.prefix(16))
        }()
        let resolvedName: String = {
            let trimmed = displayName?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            return trimmed.isEmpty ? Self.defaultDisplayName(forEndpoint: cleanEndpoint) : trimmed
        }()
        let canonicalId = id?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.id = (canonicalId?.isEmpty == false)
            ? canonicalId!
            : Self.canonicalNodeId(endpoint: cleanEndpoint, desktopPubkeyHex: cleanPk)
        self.displayName = resolvedName
        self.endpoint = cleanEndpoint
        self.desktopPubkeyHex = cleanPk
        self.desktopFingerprintHex = resolvedFp
        self.deviceId = deviceId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? "ios-selfware-mobile"
            : deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        self.lastVerifiedAtUnixMs = lastVerifiedAtUnixMs
    }

    public var shortFingerprint: String {
        String(desktopFingerprintHex.prefix(12))
    }

    public var isValidPinnedIdentity: Bool {
        guard !endpoint.isEmpty,
              let url = URL(string: endpoint),
              case .success = SovereignLanPinningValidator.validateLexicalUrl(url),
              MeshHexCodec.isValidLowerOrUpperHex(desktopPubkeyHex, byteCount: 32),
              let pkBytes = MeshHexCodec.decodeHex(desktopPubkeyHex)
        else {
            return false
        }
        let expectedFp = String(SovereignLanTranscriptAuthenticator.sha256Hex(pkBytes).prefix(16))
        return !desktopFingerprintHex.isEmpty
            && expectedFp.hasPrefix(desktopFingerprintHex.lowercased())
    }

    public static func canonicalNodeId(endpoint: String, desktopPubkeyHex: String) -> String {
        "\(sanitizeMetadataEndpoint(endpoint).lowercased())|\(desktopPubkeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased())"
    }

    /// Strips query strings, fragments, embedded credentials, and trailing slashes so `UserDefaults` never stores secrets.
    public static func sanitizeMetadataEndpoint(_ rawEndpoint: String) -> String {
        let trimmed = rawEndpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/ \t\r\n"))
        guard !trimmed.isEmpty,
              var components = URLComponents(string: trimmed)
        else {
            return trimmed
        }
        components.user = nil
        components.password = nil
        components.query = nil
        components.fragment = nil
        if components.path == "/" {
            components.path = ""
        }
        return (components.url?.absoluteString ?? trimmed)
            .trimmingCharacters(in: CharacterSet(charactersIn: "/ "))
    }

    public static func defaultDisplayName(forEndpoint endpoint: String) -> String {
        guard let components = URLComponents(string: endpoint),
              let host = components.host,
              !host.isEmpty
        else {
            return endpoint
        }
        if let port = components.port {
            return "\(host):\(port)"
        }
        return host
    }
}

/// Fail-closed reason explaining why remote approval release is blocked (`P0-1`, `AGENTS.md` Rule 3).
public enum ApprovalBlockReason: Equatable, Sendable {
    case airGapHardLocked
    case missingQrPinnedSession
    case nonHardwareKeyProvenance(KeyOriginProvenance)
    case signingBlocked(reason: String?)
}

/// Honest fail-closed presentation model for the `Approve` CTA in `ApprovalDiffBottomSheet` (`P0-1`).
public struct ApprovalCtaState: Equatable, Sendable {
    public let isBlocked: Bool
    public let isDisabled: Bool
    public let label: String
    public let accessibilityHint: String
    public let blockReason: ApprovalBlockReason?
    public let usesVerifiedGreenFill: Bool
    public let surfaceOpacity: Double

    public init(
        isBlocked: Bool,
        isDisabled: Bool,
        label: String,
        accessibilityHint: String,
        blockReason: ApprovalBlockReason?,
        usesVerifiedGreenFill: Bool,
        surfaceOpacity: Double
    ) {
        self.isBlocked = isBlocked
        self.isDisabled = isDisabled
        self.label = label
        self.accessibilityHint = accessibilityHint
        self.blockReason = blockReason
        self.usesVerifiedGreenFill = usesVerifiedGreenFill
        self.surfaceOpacity = surfaceOpacity
    }
}

// MARK: - Unified Production + Preview-Sandbox Control Plane Store (DeviceMeshHub + Pinned LAN)

/// Transactional hardware-backed Control Plane controller uniting:
/// - Real `DeviceMeshHub` wire protocol (`POST /api/mesh/pair`, signed `GET /api/mesh/approvals`,
///   `POST /api/mesh/approvals/:id/decide` with Secure Enclave P-256 attestation via `AirGapNetworkController`)
/// - Mutually HMAC-authenticated `SovereignLanPinnedTransport` + `AirGapTransferPolicyController`
/// - Honest Production defaults (`pendingApprovals = []`, `pdvrCards = []`, `checkpoints = []`,
///   `contextUsedTokens = nil` -> `"UNMEASURED"`, `budgetUsedPercent = nil` -> `"UNMEASURED"`)
/// - Isolated Preview Sandbox (`-SELFWARE_CONTROL_PREVIEW` or explicit toggle) that never calls FFI or alters `PrivacyLedger`.
public typealias ControlPlaneViewModel = ControlPlaneStore

@MainActor
public final class ControlPlaneStore: ObservableObject {
    public nonisolated static let previewLaunchArgument = "-SELFWARE_CONTROL_PREVIEW"
    public nonisolated static let recentPairedNodesDefaultsKey = "design.selfware.substrate.control.recentPairedNodes.v1"
    public nonisolated static let maxRecentPairedNodes = 8

    public typealias HardwareSignerHandler = @Sendable (
        _ approval: MobilePendingApproval,
        _ decision: String,
        _ modifyNote: String?
    ) async -> HardwareApprovalAssertion?

    @Published public var executionMode: ExecutionMode = .askFirst
    @Published public var selectedRole: SwarmWorkerRole = .all

    // Explicit Preview Sandbox mode flag (`false` by default in production) & monotonic mode-transition generation fence (`P1 #8`)
    @Published public private(set) var isPreviewMode: Bool
    @Published public private(set) var modeTransitionGeneration: UInt64 = 0

    // Live Production State (strictly empty / unmeasured until real measured telemetry arrives)
    @Published public var isRunPaused: Bool = false
    @Published public var activeOperationId: UInt64? = nil
    @Published public var isOperationActive: Bool = false
    @Published public var contextUsedTokens: Int? = nil
    @Published public var contextWindowTokens: Int? = nil
    @Published public var budgetUsedPercent: Double? = nil
    @Published public var pairedEndpoint: String? = nil
    @Published public private(set) var pairedDesktopPublicKeyHex: String? = nil
    @Published public private(set) var pairedDesktopFingerprintHex: String? = nil
    @Published public private(set) var qrPinnedMeshSession: QrPinnedMeshSession? = nil
    @Published public var pairedDeviceId: String = "ios-selfware-mobile"
    @Published public var meshStatusNote: String? = nil
    @Published public var activeKeyProvenance: KeyOriginProvenance? = nil
    @Published public private(set) var recentPairedNodes: [PairedDesktopNodeSummary] = []

    /// Live remote approvals fetched from a paired desktop LAN node (`[]` in production until polled).
    @Published public var pendingApprovals: [MobilePendingApproval] = []
    /// Alias matching `P0 #3` live approval queue contract (`livePendingApprovals` <-> `pendingApprovals`).
    public var livePendingApprovals: [MobilePendingApproval] {
        get { pendingApprovals }
        set { pendingApprovals = newValue }
    }

    /// Segregated local preview demo cards (`LOCAL PREVIEW SANDBOX (NO REMOTE MUTATION)`).
    @Published public var previewApprovals: [MobilePendingApproval] = [ControlPlaneStore.previewApprovalCard]
    public var previewPendingApprovals: [MobilePendingApproval] {
        previewApprovals
    }

    @Published public var activeApprovalSheet: MobilePendingApproval? = nil
    @Published public private(set) var approvalSubmissionStates: [String: ApprovalSubmissionState] = [:]
    @Published public var lastDecisionReceipt: String? = nil
    @Published public var lastPreviewSandboxReceipt: String? = nil
    @Published public var lastApprovalErrorBanner: String? = nil
    @Published public var lastDecisionError: String? = nil
    @Published public private(set) var isSubmittingDecision: Bool = false
    @Published public private(set) var isPairingInFlight: Bool = false
    /// Fail-closed indicator flipped to `true` whenever `recordNetworkOutcome` throws, returns `ok: false`,
    /// or fails to persist an outcome (`P0 #1`, `P0 #2`, `AGENTS.md` Rule 3).
    @Published public private(set) var ledgerDegraded: Bool = false
    @Published public var pdvrCards: [PdvrTraceCardModel] = []
    @Published public var checkpoints: [FrostCheckpointEntry] = []

    // Isolated Preview Sandbox State (never mixed with live production properties or FFI)
    @Published public private(set) var previewIsRunPaused: Bool = false
    @Published public private(set) var previewPdvrCards: [PdvrTraceCardModel] = ControlPlaneStore.previewPdvrCards
    @Published public private(set) var previewCheckpoints: [FrostCheckpointEntry] = ControlPlaneStore.previewCheckpoints
    @Published public private(set) var previewContextUsedTokens: Int = 14_200
    @Published public private(set) var previewContextWindowTokens: Int = 32_768
    @Published public private(set) var previewBudgetUsedPercent: Double = 0.34
    @Published public private(set) var previewDecisionReceipt: String? = nil
    @Published public private(set) var previewStatusNote: String? =
        "Preview sandbox active — demo fixtures only (0 FFI calls, 0 network bytes)."

    /// When `true` (modal hardened sheet / `SovereignLanPinnedTransport` init), renders the segregated
    /// `LOCAL PREVIEW SANDBOX` card section beneath live permission gates.
    @Published public var showsSegregatedPreviewSandboxSection: Bool = false

    public let transferPolicy: AirGapTransferPolicyController
    public var transport: SovereignLanPinnedTransport
    public var hardwareApprovalSigner: HardwareSignerHandler
    public private(set) var networkController: AirGapNetworkController

    private var client: (any SelfwareSubstrateManaging)?
    private var biometricSigner: any BiometricAssertionSigning
    private let backgroundExecutor: SubstrateBackgroundExecutor
    private var pairedSessionSecret: Data? = nil
    private var inMemorySessionSecretsByNodeId: [String: Data] = [:]
    private let sessionSecretStore: PairedSessionSecretKeychainStore
    private var verifiedNodeIdsInSession: Set<String> = []
    private let recentNodesDefaults: UserDefaults
    private let recentNodesStorageKey: String
    private var consumedNonces: Set<String> = []
    private var hardLockObserverId: UUID? = nil

    public var onRollbackCheckpoint: ((FrostCheckpointEntry) async -> Result<String, Error>)?
    public var onCancelActiveOperation: (() -> Void)?
    public var onLedgerUpdated: ((PrivacyLedger) -> Void)?

    public nonisolated static func extractPairedSessionSecret(fromPairingUri rawUri: String) -> Data? {
        let trimmed = rawUri.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let outer = URLComponents(string: trimmed),
              let rawSecret = outer.queryItems?.first(where: {
                  $0.name == "sec" || $0.name == "secret" || $0.name == "psk" || $0.name == "session_secret"
              })?.value?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawSecret.isEmpty
        else {
            return nil
        }
        if rawSecret.count >= 32,
           rawSecret.count.isMultiple(of: 2),
           let decodedHex = MeshHexCodec.decodeHex(rawSecret),
           decodedHex.count >= 16
        {
            return decodedHex
        }
        let utf8 = Data(rawSecret.utf8)
        return utf8.count >= 16 ? utf8 : nil
    }

    public init(
        arguments: [String] = ProcessInfo.processInfo.arguments,
        networkController: AirGapNetworkController? = nil,
        client: (any SelfwareSubstrateManaging)? = nil,
        biometricSigner: (any BiometricAssertionSigning)? = nil,
        backgroundExecutor: SubstrateBackgroundExecutor = SubstrateBackgroundExecutor(),
        userDefaults: UserDefaults = .standard,
        recentNodesDefaultsKey: String = ControlPlaneStore.recentPairedNodesDefaultsKey,
        sessionSecretKeychainService: String = PairedSessionSecretKeychainStore.defaultService
    ) {
        self.isPreviewMode = arguments.contains(Self.previewLaunchArgument)
        self.transferPolicy = .shared
        self.transport = SovereignLanPinnedTransport(transferPolicy: .shared)
        self.hardwareApprovalSigner = { approval, decision, note in
            HardwareApprovalKeyProvider.signWithSecureEnclave(
                approval: approval,
                decision: decision,
                modifyNote: note
            )
        }
        self.networkController = networkController ?? AirGapNetworkController.shared
        self.client = client
        self.biometricSigner = biometricSigner ?? SecureEnclaveBiometricKeyManager()
        self.backgroundExecutor = backgroundExecutor
        self.sessionSecretStore = PairedSessionSecretKeychainStore(service: sessionSecretKeychainService)
        self.recentNodesDefaults = userDefaults
        self.recentNodesStorageKey = recentNodesDefaultsKey
        self.recentPairedNodes = Self.loadPersistedRecentNodes(
            from: userDefaults,
            key: recentNodesDefaultsKey
        )
        self.ledgerDegraded = self.networkController.isLedgerDegraded || (client?.isPrivacyLedgerDegraded ?? false)
        rehydrateSessionFromNativeClient()
    }

    public init(
        transferPolicy: AirGapTransferPolicyController,
        transport: SovereignLanPinnedTransport? = nil,
        hardwareApprovalSigner: HardwareSignerHandler? = nil,
        arguments: [String] = [],
        userDefaults: UserDefaults = .standard,
        recentNodesDefaultsKey: String = ControlPlaneStore.recentPairedNodesDefaultsKey,
        sessionSecretKeychainService: String = PairedSessionSecretKeychainStore.defaultService
    ) {
        self.isPreviewMode = arguments.contains(Self.previewLaunchArgument)
        self.transferPolicy = transferPolicy
        self.transport = transport ?? SovereignLanPinnedTransport(transferPolicy: transferPolicy)
        self.hardwareApprovalSigner = hardwareApprovalSigner ?? { approval, decision, note in
            HardwareApprovalKeyProvider.signWithSecureEnclave(
                approval: approval,
                decision: decision,
                modifyNote: note
            )
        }
        self.networkController = AirGapNetworkController(initiallyHardLocked: transferPolicy.airGapHardLocked)
        self.client = nil
        self.biometricSigner = SecureEnclaveBiometricKeyManager()
        self.backgroundExecutor = SubstrateBackgroundExecutor()
        self.sessionSecretStore = PairedSessionSecretKeychainStore(service: sessionSecretKeychainService)
        self.recentNodesDefaults = userDefaults
        self.recentNodesStorageKey = recentNodesDefaultsKey
        self.showsSegregatedPreviewSandboxSection = true
        self.recentPairedNodes = Self.loadPersistedRecentNodes(
            from: userDefaults,
            key: recentNodesDefaultsKey
        )
        self.hardLockObserverId = transferPolicy.addHardLockObserver { [weak self] in
            Task { @MainActor [weak self] in
                self?.meshStatusNote = "Air-Gap Hard Lock engaged — in-flight LAN requests cancelled."
            }
        }
    }

    deinit {
        if let id = hardLockObserverId {
            transferPolicy.removeHardLockObserver(id)
        }
    }

    public func configureDependencies(
        client: (any SelfwareSubstrateManaging)?,
        networkController: AirGapNetworkController? = nil,
        biometricSigner: (any BiometricAssertionSigning)? = nil,
        onRollbackCheckpoint: ((FrostCheckpointEntry) async -> Result<String, Error>)? = nil,
        onCancelActiveOperation: (() -> Void)? = nil,
        onLedgerUpdated: ((PrivacyLedger) -> Void)? = nil
    ) {
        self.client = client
        if let networkController {
            self.networkController = networkController
        }
        if let biometricSigner {
            self.biometricSigner = biometricSigner
        }
        if let onRollbackCheckpoint {
            self.onRollbackCheckpoint = onRollbackCheckpoint
        }
        if let onCancelActiveOperation {
            self.onCancelActiveOperation = onCancelActiveOperation
        }
        if let onLedgerUpdated {
            self.onLedgerUpdated = onLedgerUpdated
        }
        self.ledgerDegraded = self.ledgerDegraded
            || self.networkController.isLedgerDegraded
            || (client?.isPrivacyLedgerDegraded ?? false)
        rehydrateSessionFromNativeClient()
    }

    public var isPrivacyLedgerDegraded: Bool {
        ledgerDegraded || networkController.isLedgerDegraded || (client?.isPrivacyLedgerDegraded ?? false)
    }

    public func markLedgerDegraded(_ degraded: Bool = true) {
        ledgerDegraded = degraded
        if degraded {
            client?.markPrivacyLedgerDegraded(true)
        }
    }

    /// Centralized fail-closed `recordNetworkOutcome` dispatcher (`P0 #1`, `P1 #4`, `AGENTS.md` Rule 3):
    /// - Routes through `networkController.emitOutcomeChecked` when `viaNetworkController` is `true`,
    ///   and guarantees fallback delivery to `self.client?.recordNetworkOutcome` whenever `persisted == nil`.
    /// - Never uses `try?`: any thrown error, `ok: false` response, `ledgerDegraded == true`, or missing
    ///   persistence when `client != nil` / `requirePersistedLedger == true` marks `ledgerDegraded = true`
    ///   on both `ControlPlaneStore` and `client`, and propagates the error.
    @discardableResult
    private func recordCheckedNetworkOutcome(
        _ outcome: NetworkSocketOutcome,
        viaNetworkController: Bool,
        generation: UInt64,
        requirePersistedLedger: Bool,
        unpersistedError: Error? = nil
    ) async throws -> PrivacyLedger? {
        let net = networkController
        let exec = backgroundExecutor
        let attachedClient = client
        do {
            var persisted: PrivacyLedger? = nil
            if viaNetworkController {
                persisted = try await exec.run {
                    try net.emitOutcomeChecked(outcome)
                }
            }
            if persisted == nil, let attachedClient {
                persisted = try await exec.run {
                    try attachedClient.recordNetworkOutcome(outcome)
                }
            }
            if let persisted {
                if persisted.ledgerDegraded || persisted.isFailClosedBlocked {
                    markLedgerDegraded(true)
                }
                if modeTransitionGeneration == generation {
                    onLedgerUpdated?(persisted)
                }
                return persisted
            }
            if attachedClient != nil || requirePersistedLedger {
                markLedgerDegraded(true)
                throw unpersistedError ?? MeshProtocolError.desktopSignatureInvalid(
                    "Native recordNetworkOutcome returned nil; refusing unpersisted network outcome."
                )
            }
            return nil
        } catch {
            markLedgerDegraded(true)
            throw error
        }
    }

    private func recordFailureNetworkOutcome(
        _ outcome: NetworkSocketOutcome,
        viaNetworkController: Bool,
        generation: UInt64
    ) async {
        do {
            _ = try await recordCheckedNetworkOutcome(
                outcome,
                viaNetworkController: viaNetworkController,
                generation: generation,
                requirePersistedLedger: client != nil
            )
        } catch {
            markLedgerDegraded(true)
        }
    }

    private nonisolated static func transportFailureSocketOutcome(
        purpose: String,
        url: URL,
        method: String,
        error: SovereignLanTransportError
    ) -> NetworkSocketOutcome {
        switch error {
        case .non2xxStatus(let code):
            return NetworkSocketOutcome(
                purpose: purpose,
                url: url.absoluteString,
                method: method,
                statusCode: code,
                txBytes: 0,
                estimatedHeaderTxBytes: 0,
                measuredBodyTxBytes: 0,
                rxBytes: 0,
                txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                blocked: true,
                blockReason: "http_status_\(code)",
                hardLocked: false
            )
        case .redirectBlocked(let code):
            return NetworkSocketOutcome(
                purpose: purpose,
                url: url.absoluteString,
                method: method,
                statusCode: code,
                txBytes: 0,
                estimatedHeaderTxBytes: 0,
                measuredBodyTxBytes: 0,
                rxBytes: 0,
                txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                blocked: true,
                blockReason: "redirect_blocked_\(code)",
                hardLocked: false
            )
        case .airGapHardLocked:
            return NetworkSocketOutcome(
                purpose: purpose,
                url: url.absoluteString,
                method: method,
                txBytes: 0,
                estimatedHeaderTxBytes: 0,
                measuredBodyTxBytes: 0,
                rxBytes: 0,
                txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                blocked: true,
                blockReason: "air_gap_hard_lock",
                hardLocked: true
            )
        case .validationFailed(let valErr):
            let reason: String
            if case .nonPrivateResolvedIp = valErr {
                reason = "dns_rebind_blocked"
            } else {
                reason = "lan_validation_blocked"
            }
            return NetworkSocketOutcome(
                purpose: purpose,
                url: url.absoluteString,
                method: method,
                txBytes: 0,
                estimatedHeaderTxBytes: 0,
                measuredBodyTxBytes: 0,
                rxBytes: 0,
                txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                blocked: true,
                blockReason: reason,
                hardLocked: false
            )
        default:
            return NetworkSocketOutcome(
                purpose: purpose,
                url: url.absoluteString,
                method: method,
                txBytes: 0,
                estimatedHeaderTxBytes: 0,
                measuredBodyTxBytes: 0,
                rxBytes: 0,
                txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                blocked: true,
                blockReason: "transport_blocked",
                hardLocked: false
            )
        }
    }

    /// Rehydrates `qrPinnedMeshSession` from native `"paired_mesh_session"` in `sw_mobile_privacy_ledger_json` (`P1 #9d`),
    /// strictly requiring `desktop_ack_verified == true` before marking the store paired.
    @discardableResult
    public func rehydrateSessionFromNativeClient() -> QrPinnedMeshSession? {
        guard let client else {
            return qrPinnedMeshSession
        }
        let nativeSession = client.reloadNativePairedMeshSession()
        guard let nativeSession, nativeSession.isValidPinnedIdentity else {
            self.qrPinnedMeshSession = nil
            self.pairedEndpoint = nil
            self.pairedDesktopPublicKeyHex = nil
            self.pairedDesktopFingerprintHex = nil
            self.pairedSessionSecret = nil
            return nil
        }
        let cleanEndpoint = nativeSession.endpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/ "))
        let cleanPk = nativeSession.desktopPubkeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let resolvedFp: String = {
            if let fp = nativeSession.desktopFingerprintHex, !fp.isEmpty {
                return fp
            }
            if let pkBytes = MeshHexCodec.decodeHex(cleanPk), pkBytes.count == 32 {
                return String(SovereignLanTranscriptAuthenticator.sha256Hex(pkBytes).prefix(16))
            }
            return ""
        }()
        if !nativeSession.deviceId.isEmpty {
            self.pairedDeviceId = nativeSession.deviceId
        }
        if nativeSession.desktopAckVerified {
            let hydrated = QrPinnedMeshSession(
                endpoint: cleanEndpoint,
                desktopPubkeyHex: cleanPk,
                desktopFingerprintHex: resolvedFp,
                deviceId: self.pairedDeviceId,
                pinnedAtUnixMs: nativeSession.pinnedAtUnixMs,
                desktopAckVerified: true
            )
            let canonicalId = PairedDesktopNodeSummary.canonicalNodeId(
                endpoint: cleanEndpoint,
                desktopPubkeyHex: cleanPk
            )
            let reloadedSecret = sessionSecretStore.loadSecret(forNodeId: canonicalId)
                ?? inMemorySessionSecretsByNodeId[canonicalId]
            self.qrPinnedMeshSession = hydrated
            self.pairedEndpoint = cleanEndpoint
            self.pairedDesktopPublicKeyHex = cleanPk
            self.pairedDesktopFingerprintHex = resolvedFp
            self.pairedSessionSecret = reloadedSecret
            self.recordVerifiedPairedNode(
                endpoint: cleanEndpoint,
                desktopPubkeyHex: cleanPk,
                desktopFingerprintHex: resolvedFp,
                inMemorySessionSecret: reloadedSecret
            )
            return hydrated
        } else {
            // Unverified native session MUST NEVER mark paired!
            self.qrPinnedMeshSession = QrPinnedMeshSession(
                endpoint: cleanEndpoint,
                desktopPubkeyHex: cleanPk,
                desktopFingerprintHex: resolvedFp,
                deviceId: self.pairedDeviceId,
                pinnedAtUnixMs: nativeSession.pinnedAtUnixMs,
                desktopAckVerified: false
            )
            self.pairedEndpoint = nil
            self.pairedDesktopPublicKeyHex = nil
            self.pairedDesktopFingerprintHex = nil
            self.pairedSessionSecret = nil
            return self.qrPinnedMeshSession
        }
    }

    private func restoreOrClearPairedSessionAfterFailedRepair(
        previousSession: QrPinnedMeshSession?,
        previousEndpoint: String?,
        previousPk: String?,
        previousFp: String?,
        previousSecret: Data?
    ) {
        if let client {
            if let nativeSession = client.reloadNativePairedMeshSession(),
               nativeSession.isValidPinnedIdentity,
               nativeSession.desktopAckVerified
            {
                let cleanEp = nativeSession.endpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/ "))
                let cleanPk = nativeSession.desktopPubkeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                let fp: String = {
                    if let nfp = nativeSession.desktopFingerprintHex, !nfp.isEmpty {
                        return nfp
                    }
                    if let pkBytes = MeshHexCodec.decodeHex(cleanPk), pkBytes.count == 32 {
                        return String(SovereignLanTranscriptAuthenticator.sha256Hex(pkBytes).prefix(16))
                    }
                    return previousFp ?? ""
                }()
                self.qrPinnedMeshSession = QrPinnedMeshSession(
                    endpoint: cleanEp,
                    desktopPubkeyHex: cleanPk,
                    desktopFingerprintHex: fp,
                    deviceId: nativeSession.deviceId.isEmpty ? pairedDeviceId : nativeSession.deviceId,
                    pinnedAtUnixMs: nativeSession.pinnedAtUnixMs,
                    desktopAckVerified: true
                )
                self.pairedEndpoint = cleanEp
                self.pairedDesktopPublicKeyHex = cleanPk
                self.pairedDesktopFingerprintHex = fp
                if let prevEp = previousEndpoint?.trimmingCharacters(in: CharacterSet(charactersIn: "/ ")),
                   let prevPk = previousPk,
                   prevEp.caseInsensitiveCompare(cleanEp) == .orderedSame,
                   prevPk.caseInsensitiveCompare(cleanPk) == .orderedSame
                {
                    let nodeId = PairedDesktopNodeSummary.canonicalNodeId(endpoint: cleanEp, desktopPubkeyHex: cleanPk)
                    self.pairedSessionSecret = previousSecret
                        ?? sessionSecretStore.loadSecret(forNodeId: nodeId)
                        ?? inMemorySessionSecretsByNodeId[nodeId]
                } else {
                    let nodeId = PairedDesktopNodeSummary.canonicalNodeId(endpoint: cleanEp, desktopPubkeyHex: cleanPk)
                    self.pairedSessionSecret = sessionSecretStore.loadSecret(forNodeId: nodeId)
                        ?? inMemorySessionSecretsByNodeId[nodeId]
                }
                return
            }
            // Native session is missing or `desktop_ack_verified != true` -> fail closed to unpaired/unknown!
            self.qrPinnedMeshSession = nil
            self.pairedEndpoint = nil
            self.pairedDesktopPublicKeyHex = nil
            self.pairedDesktopFingerprintHex = nil
            self.pairedSessionSecret = nil
            client.clearQrPinnedSession()
            return
        }

        // Pure in-memory store with `client == nil`: only restore if previous session had desktopAckVerified == true.
        if let prev = previousSession, prev.isValidPinnedIdentity, prev.desktopAckVerified {
            self.qrPinnedMeshSession = prev
            self.pairedEndpoint = previousEndpoint
            self.pairedDesktopPublicKeyHex = previousPk
            self.pairedDesktopFingerprintHex = previousFp
            self.pairedSessionSecret = previousSecret
        } else {
            self.qrPinnedMeshSession = nil
            self.pairedEndpoint = nil
            self.pairedDesktopPublicKeyHex = nil
            self.pairedDesktopFingerprintHex = nil
            self.pairedSessionSecret = nil
        }
    }

    /// Configures a verified QR-pinned endpoint + desktop Ed25519 public key + mutual session key (`P0 #4` & `P1 #5`).
    public func setVerifiedPairedSession(
        endpoint: String,
        sessionSecret: Data,
        desktopPubkeyHex: String = "",
        displayName: String? = nil
    ) throws {
        guard sessionSecret.count >= 16 else {
            throw SovereignLanTransportError.missingPairedSessionKey
        }
        let cleanPk = desktopPubkeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard MeshHexCodec.isValidLowerOrUpperHex(cleanPk, byteCount: 32),
              let pkBytes = MeshHexCodec.decodeHex(cleanPk)
        else {
            throw SovereignLanTransportError.missingQrPinnedSession
        }
        let cleanEndpoint = endpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/ "))
        guard !cleanEndpoint.isEmpty, let url = URL(string: cleanEndpoint) else {
            throw SovereignLanTransportError.validationFailed(.invalidHostSyntax(endpoint))
        }
        switch SovereignLanPinningValidator.validateAndResolve(url: url, resolver: transport.resolver) {
        case .success:
            let computedFp = String(SovereignLanTranscriptAuthenticator.sha256Hex(pkBytes).prefix(16))
            if let existingEp = self.pairedEndpoint,
               existingEp.caseInsensitiveCompare(cleanEndpoint) != .orderedSame
               || self.pairedDesktopPublicKeyHex?.caseInsensitiveCompare(cleanPk) != .orderedSame
            {
                self.pendingApprovals.removeAll()
                self.activeApprovalSheet = nil
                self.approvalSubmissionStates.removeAll()
            }
            self.pairedEndpoint = cleanEndpoint
            self.pairedDesktopPublicKeyHex = cleanPk
            self.pairedDesktopFingerprintHex = computedFp
            self.pairedSessionSecret = sessionSecret
            self.qrPinnedMeshSession = QrPinnedMeshSession(
                endpoint: cleanEndpoint,
                desktopPubkeyHex: cleanPk,
                desktopFingerprintHex: computedFp,
                deviceId: pairedDeviceId,
                desktopAckVerified: true
            )
            self.recordVerifiedPairedNode(
                endpoint: cleanEndpoint,
                desktopPubkeyHex: cleanPk,
                desktopFingerprintHex: computedFp,
                displayName: displayName,
                inMemorySessionSecret: sessionSecret
            )
        case .failure(let err):
            throw SovereignLanTransportError.validationFailed(err)
        }
    }

    public func clearPairedSession() {
        if let ep = self.pairedEndpoint, let pk = self.pairedDesktopPublicKeyHex {
            let activeNodeId = PairedDesktopNodeSummary.canonicalNodeId(endpoint: ep, desktopPubkeyHex: pk)
            sessionSecretStore.deleteSecret(forNodeId: activeNodeId)
            inMemorySessionSecretsByNodeId.removeValue(forKey: activeNodeId)
            verifiedNodeIdsInSession.remove(activeNodeId)
        }
        sessionSecretStore.deleteAllSecrets()
        inMemorySessionSecretsByNodeId.removeAll()
        self.pairedEndpoint = nil
        self.pairedDesktopPublicKeyHex = nil
        self.pairedDesktopFingerprintHex = nil
        self.pairedSessionSecret = nil
        self.qrPinnedMeshSession = nil
        self.client?.clearQrPinnedSession()
    }

    // MARK: - Paired Desktop Node Switcher & Secret-Free `UserDefaults` History (`P1-2`)

    public var activePairedNodeSummary: PairedDesktopNodeSummary? {
        guard let ep = pairedEndpoint?.trimmingCharacters(in: CharacterSet(charactersIn: "/ ")),
              !ep.isEmpty,
              let pk = pairedDesktopPublicKeyHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !pk.isEmpty
        else {
            return nil
        }
        let targetId = PairedDesktopNodeSummary.canonicalNodeId(endpoint: ep, desktopPubkeyHex: pk)
        if let existing = recentPairedNodes.first(where: { $0.id == targetId }) {
            return existing
        }
        return PairedDesktopNodeSummary(
            endpoint: ep,
            desktopPubkeyHex: pk,
            desktopFingerprintHex: pairedDesktopFingerprintHex,
            deviceId: pairedDeviceId
        )
    }

    public func isActivePairedNode(_ node: PairedDesktopNodeSummary) -> Bool {
        guard let activeEp = pairedEndpoint?.trimmingCharacters(in: CharacterSet(charactersIn: "/ ")),
              let activePk = pairedDesktopPublicKeyHex
        else {
            return false
        }
        return activeEp.caseInsensitiveCompare(node.endpoint) == .orderedSame
            && activePk.caseInsensitiveCompare(node.desktopPubkeyHex) == .orderedSame
    }

    @discardableResult
    public func recordRecentPairedNode(_ node: PairedDesktopNodeSummary) -> Bool {
        guard node.isValidPinnedIdentity else {
            return false
        }
        var updated = recentPairedNodes.filter { $0.id != node.id }
        updated.insert(node, at: 0)
        if updated.count > Self.maxRecentPairedNodes {
            updated = Array(updated.prefix(Self.maxRecentPairedNodes))
        }
        recentPairedNodes = updated
        persistRecentNodesToDefaults(updated)
        return true
    }

    private func recordVerifiedPairedNode(
        endpoint: String,
        desktopPubkeyHex: String,
        desktopFingerprintHex: String,
        displayName: String? = nil,
        inMemorySessionSecret: Data? = nil
    ) {
        let canonicalId = PairedDesktopNodeSummary.canonicalNodeId(
            endpoint: endpoint,
            desktopPubkeyHex: desktopPubkeyHex
        )
        let preservedName = displayName
            ?? recentPairedNodes.first(where: { $0.id == canonicalId })?.displayName
        let summary = PairedDesktopNodeSummary(
            id: canonicalId,
            displayName: preservedName,
            endpoint: endpoint,
            desktopPubkeyHex: desktopPubkeyHex,
            desktopFingerprintHex: desktopFingerprintHex,
            deviceId: pairedDeviceId,
            lastVerifiedAtUnixMs: UInt64(Date().timeIntervalSince1970 * 1000)
        )
        if let secret = inMemorySessionSecret, secret.count >= 16 {
            inMemorySessionSecretsByNodeId[summary.id] = secret
            _ = sessionSecretStore.saveSecret(secret, forNodeId: summary.id)
        }
        verifiedNodeIdsInSession.insert(summary.id)
        _ = recordRecentPairedNode(summary)
    }

    /// Switches the active QR-pinned desktop target cleanly between paired nodes (e.g., workstation <-> laptop).
    /// Clears stale pending approvals from the previous node so cross-node TOCTOU confusion is impossible,
    /// and never trusts unverified cold-loaded `UserDefaults` metadata without an authenticated session.
    @discardableResult
    public func switchActivePairedNode(_ node: PairedDesktopNodeSummary) -> Bool {
        guard !isPreviewMode else {
            previewStatusNote = "Disable Preview Sandbox Mode before switching live desktop LAN nodes."
            return false
        }
        guard node.isValidPinnedIdentity,
              let url = URL(string: node.endpoint)
        else {
            lastDecisionError = "SIGNING BLOCKED · Refusing malformed or non-LAN desktop node summary."
            meshStatusNote = lastDecisionError
            SelfwareHaptics.milestoneGuardrail()
            return false
        }
        if let resolver = transport.resolver {
            if case .failure(let err) = SovereignLanPinningValidator.validateAndResolve(url: url, resolver: resolver) {
                lastDecisionError = err.localizedDescription
                meshStatusNote = err.localizedDescription
                SelfwareHaptics.milestoneGuardrail()
                return false
            }
        }

        let changingTarget = !isActivePairedNode(node)
        if changingTarget {
            pendingApprovals.removeAll()
            activeApprovalSheet = nil
            approvalSubmissionStates.removeAll()
            lastDecisionReceipt = nil
            lastDecisionError = nil
            lastApprovalErrorBanner = nil
        }

        let vaultSessionVerified: Bool = {
            guard let nativeSession = client?.currentQrPinnedSession else {
                return false
            }
            return nativeSession.desktopAckVerified
                && nativeSession.endpoint.caseInsensitiveCompare(node.endpoint) == .orderedSame
                && nativeSession.desktopPubkeyHex.caseInsensitiveCompare(node.desktopPubkeyHex) == .orderedSame
        }()
        let isVerifiedInRuntime = verifiedNodeIdsInSession.contains(node.id) || vaultSessionVerified

        let reloadedSecret = sessionSecretStore.loadSecret(forNodeId: node.id)
            ?? inMemorySessionSecretsByNodeId[node.id]
        if let reloadedSecret {
            inMemorySessionSecretsByNodeId[node.id] = reloadedSecret
        }
        self.pairedEndpoint = node.endpoint
        self.pairedDesktopPublicKeyHex = node.desktopPubkeyHex
        self.pairedDesktopFingerprintHex = node.desktopFingerprintHex
        self.pairedSessionSecret = reloadedSecret
        self.qrPinnedMeshSession = QrPinnedMeshSession(
            endpoint: node.endpoint,
            desktopPubkeyHex: node.desktopPubkeyHex,
            desktopFingerprintHex: node.desktopFingerprintHex,
            deviceId: node.deviceId,
            pinnedAtUnixMs: node.lastVerifiedAtUnixMs,
            desktopAckVerified: isVerifiedInRuntime
        )
        _ = recordRecentPairedNode(node)

        if isVerifiedInRuntime {
            meshStatusNote = "Switched active QR-pinned desktop target to \(node.displayName) (\(node.endpoint))."
        } else {
            meshStatusNote = "Selected recent node \(node.displayName) — re-verify QR handshake to unlock remote signing."
        }
        return true
    }

    @discardableResult
    public func switchActivePairedNode(id: String) -> Bool {
        guard let match = recentPairedNodes.first(where: { $0.id == id }) else {
            return false
        }
        return switchActivePairedNode(match)
    }

    public func removeRecentPairedNode(id: String) {
        let removingActive = recentPairedNodes.first(where: { $0.id == id }).map(isActivePairedNode) ?? false
        recentPairedNodes.removeAll { $0.id == id }
        sessionSecretStore.deleteSecret(forNodeId: id)
        inMemorySessionSecretsByNodeId.removeValue(forKey: id)
        verifiedNodeIdsInSession.remove(id)
        persistRecentNodesToDefaults(recentPairedNodes)
        if removingActive {
            clearPairedSession()
        }
    }

    public func clearRecentPairedNodes() {
        recentPairedNodes.removeAll()
        sessionSecretStore.deleteAllSecrets()
        inMemorySessionSecretsByNodeId.removeAll()
        verifiedNodeIdsInSession.removeAll()
        recentNodesDefaults.removeObject(forKey: recentNodesStorageKey)
    }

    private func persistRecentNodesToDefaults(_ nodes: [PairedDesktopNodeSummary]) {
        guard let encoded = try? JSONEncoder().encode(nodes) else { return }
        recentNodesDefaults.set(encoded, forKey: recentNodesStorageKey)
    }

    private nonisolated static func loadPersistedRecentNodes(
        from defaults: UserDefaults,
        key: String
    ) -> [PairedDesktopNodeSummary] {
        guard let raw = defaults.data(forKey: key),
              let decoded = try? JSONDecoder().decode([PairedDesktopNodeSummary].self, from: raw)
        else {
            return []
        }
        var seen: Set<String> = []
        var valid: [PairedDesktopNodeSummary] = []
        for entry in decoded where entry.isValidPinnedIdentity {
            if seen.insert(entry.id).inserted {
                valid.append(entry)
            }
            if valid.count >= maxRecentPairedNodes {
                break
            }
        }
        return valid
    }

    public var isAirGapHardLocked: Bool {
        if transferPolicy === AirGapTransferPolicyController.shared
            && networkController !== AirGapNetworkController.shared
        {
            return networkController.isHardLocked
        }
        return transferPolicy.airGapHardLocked || networkController.isHardLocked
    }

    /// Evaluates the fail-closed `Approve` CTA state for `approval` (`P0-1`, `AGENTS.md` Rule 3).
    public func evaluateApproveCtaState(
        for approval: MobilePendingApproval,
        airGapHardLock: Bool = false
    ) -> ApprovalCtaState {
        let subState = submissionState(for: approval.approvalId)
        return ApprovalDiffBottomSheet.resolveApproveCtaState(
            approval: approval,
            isPreviewMode: isPreviewMode || approval.isLocalPreview,
            isSubmitting: isSubmittingDecision || subState == .submitting,
            submissionState: subState,
            isAirGapHardLocked: airGapHardLock || isAirGapHardLocked,
            hasVerifiedQrPinnedSession: hasVerifiedQrPinnedSession,
            keyProvenance: activeKeyProvenance,
            isSigningBlocked: subState == .signingBlocked,
            errorMessage: approval.isLocalPreview ? nil : displayedDecisionError
        )
    }

    public var hasVerifiedQrPinnedSession: Bool {
        guard let session = qrPinnedMeshSession,
              session.isValidPinnedIdentity,
              session.desktopAckVerified,
              let endpoint = pairedEndpoint?.trimmingCharacters(in: CharacterSet(charactersIn: "/ ")),
              !endpoint.isEmpty,
              endpoint.caseInsensitiveCompare(session.endpoint) == .orderedSame,
              let pk = pairedDesktopPublicKeyHex,
              pk.caseInsensitiveCompare(session.desktopPubkeyHex) == .orderedSame
        else {
            return false
        }
        // P1 #7 & #9d: Require `desktop_ack_verified == true` via `SelfwareSubstrateManaging.currentQrPinnedSession` whenever a client is attached!
        if let client {
            guard let nativeSession = client.currentQrPinnedSession,
                  nativeSession.isValidPinnedIdentity,
                  nativeSession.desktopAckVerified,
                  nativeSession.endpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/ "))
                      .caseInsensitiveCompare(endpoint) == .orderedSame,
                  nativeSession.desktopPubkeyHex.caseInsensitiveCompare(pk) == .orderedSame
            else {
                return false
            }
        }
        return true
    }

    public var hasMutualHmacPairedSession: Bool {
        if let secret = pairedSessionSecret, secret.count >= 16, hasVerifiedQrPinnedSession {
            return true
        }
        return false
    }

    /// Explicitly switches between Live Production Mode (`false`) and isolated Preview Sandbox Mode (`true`),
    /// incrementing `modeTransitionGeneration` so any in-flight async pair/poll/decide task from the previous mode is fenced.
    public func setPreviewMode(_ enabled: Bool) {
        guard isPreviewMode != enabled else { return }
        modeTransitionGeneration &+= 1
        activeApprovalSheet = nil
        isPreviewMode = enabled
        if enabled && previewApprovals.isEmpty {
            previewApprovals = [Self.previewApprovalCard]
            previewDecisionReceipt = nil
            lastPreviewSandboxReceipt = nil
        }
    }

    // MARK: - Honest Production vs Preview Display Projections

    public var isPairedOverLan: Bool {
        guard !isPreviewMode, !isAirGapHardLocked else { return false }
        return hasVerifiedQrPinnedSession
    }

    public var canAbortActiveOperation: Bool {
        if isPreviewMode { return true }
        return isOperationActive || ((activeOperationId ?? 0) > 0)
    }

    public var displayedApprovals: [MobilePendingApproval] {
        isPreviewMode ? previewApprovals : pendingApprovals
    }

    public var filteredCards: [PdvrTraceCardModel] {
        let source = isPreviewMode ? previewPdvrCards : pdvrCards
        if selectedRole == .all { return source }
        return source.filter { $0.role == selectedRole }
    }

    public var displayedCheckpoints: [FrostCheckpointEntry] {
        isPreviewMode ? previewCheckpoints : checkpoints
    }

    public var contextFraction: Double? {
        if isPreviewMode {
            guard previewContextWindowTokens > 0 else { return nil }
            return min(max(Double(previewContextUsedTokens) / Double(previewContextWindowTokens), 0), 1)
        }
        guard let used = contextUsedTokens,
              let window = contextWindowTokens,
              window > 0
        else {
            return nil
        }
        return min(max(Double(used) / Double(window), 0), 1)
    }

    public var displayedBudgetFraction: Double? {
        if isPreviewMode {
            return min(max(previewBudgetUsedPercent, 0), 1)
        }
        guard let pct = budgetUsedPercent, pct.isFinite else { return nil }
        return min(max(pct, 0), 1)
    }

    public var displayedContextSummary: String {
        if isPreviewMode {
            return "\(previewContextUsedTokens / 1000)k / \(previewContextWindowTokens / 1000)k tok (PREVIEW)"
        }
        guard let used = contextUsedTokens,
              let window = contextWindowTokens,
              window > 0
        else {
            return "UNMEASURED"
        }
        return "\(used) / \(window) tok"
    }

    public var displayedBudgetSummary: String {
        if isPreviewMode {
            return String(format: "%.0f%% used (PREVIEW)", previewBudgetUsedPercent * 100)
        }
        guard let pct = displayedBudgetFraction else {
            return "UNMEASURED"
        }
        return String(format: "%.0f%% used", pct * 100)
    }

    public var isPartialBudgetAlert: Bool {
        (contextFraction ?? 0) >= 0.80 || (displayedBudgetFraction ?? 0) >= 0.80
    }

    public var displayedStatusNote: String? {
        isPreviewMode ? previewStatusNote : meshStatusNote
    }

    public var displayedDecisionReceipt: String? {
        isPreviewMode ? (previewDecisionReceipt ?? lastPreviewSandboxReceipt) : lastDecisionReceipt
    }

    public var displayedDecisionError: String? {
        isPreviewMode ? nil : (lastDecisionError ?? lastApprovalErrorBanner)
    }

    public func submissionState(for approvalId: String) -> ApprovalSubmissionState {
        approvalSubmissionStates[approvalId] ?? .pending
    }

    /// Synchronizes real encrypted micro-app snapshots into the Frost Recovery list without fabricating telemetry.
    public func syncCheckpointsFromVaultApps(_ apps: [MicroAppBundle]) {
        var entries: [FrostCheckpointEntry] = []
        for app in apps where app.canRollback {
            let targetVer = app.previousVersions.last ?? max(1, app.version - 1)
            entries.append(
                FrostCheckpointEntry(
                    id: "\(app.appId)-v\(targetVer)",
                    label: "\(app.name) · Rollback to v\(targetVer)",
                    timestamp: app.updatedAt ?? "local-vault",
                    state: .verified,
                    appId: app.appId
                )
            )
        }
        self.checkpoints = entries
    }

    // MARK: - Production Operation Cancellation & Real Vault Checkpoint Recovery (P1 #8)

    public func beginActiveOperation(id: UInt64) {
        activeOperationId = id
        isOperationActive = true
        isRunPaused = false
    }

    public func endActiveOperation(id: UInt64? = nil) {
        if let id, let active = activeOperationId, active != id {
            return
        }
        activeOperationId = nil
        isOperationActive = false
    }

    /// Throwing single-operation cancellation entrypoint failing closed (`SelfwareCoreError.cancellationUnavailable`)
    /// whenever `activeOperationId` is missing/`0`, `client == nil`, `handle == nil`, or `opId` is unknown (`P1 #9d`).
    @discardableResult
    public func cancelActiveNativeOperation() throws -> Int32 {
        guard let opId = activeOperationId, opId > 0 else {
            throw SelfwareCoreError.cancellationUnavailable("No active native operation ID (> 0) to cancel.")
        }
        guard let client else {
            throw SelfwareCoreError.cancellationUnavailable("Native substrate client is unavailable.")
        }
        return try client.cancelOperationChecked(opId)
    }

    public func togglePauseKillSwitch() {
        if isPreviewMode {
            previewIsRunPaused.toggle()
            if previewIsRunPaused {
                SelfwareHaptics.milestoneGuardrail()
                previewStatusNote = "Preview sandbox paused (demo only; no native FFI called)."
            } else {
                SelfwareHaptics.milestoneVerified()
                previewStatusNote = "Preview sandbox resumed in \(executionMode.rawValue) mode."
            }
            return
        }

        guard canAbortActiveOperation else {
            meshStatusNote = "No active operation to abort."
            return
        }

        guard let opId = activeOperationId, opId > 0 else {
            SelfwareHaptics.milestoneGuardrail()
            let err = SelfwareCoreError.cancellationUnavailable(
                "Refusing cancel-all fallback: no specific active operation ID (> 0) is tracked."
            )
            lastDecisionError = err.localizedDescription
            meshStatusNote = err.localizedDescription
            return
        }
        let rc = client?.cancelOperation(opId) ?? -1
        SelfwareHaptics.milestoneGuardrail()
        guard rc >= 0 else {
            let err = SelfwareCoreError.cancellationUnavailable(
                "Native sw_mobile_cancel_operation unavailable (rc=\(rc)); operation remains unconfirmed."
            )
            lastDecisionError = err.localizedDescription
            meshStatusNote = err.localizedDescription
            return
        }
        onCancelActiveOperation?()
        activeOperationId = nil
        isOperationActive = false
        isRunPaused = true
        lastDecisionError = nil
        meshStatusNote = "Abort signal sent to native operation #\(opId)."
    }

    public func resumeCheckpoint(_ checkpoint: FrostCheckpointEntry) {
        Task { @MainActor in
            _ = await self.resumeCheckpointAsync(checkpoint)
        }
    }

    @discardableResult
    public func resumeCheckpointAsync(_ checkpoint: FrostCheckpointEntry) async -> Result<String, Error> {
        let gen = modeTransitionGeneration
        if isPreviewMode {
            previewIsRunPaused = false
            SelfwareHaptics.milestoneVerified()
            let msg = "Preview sandbox resumed demo checkpoint \(checkpoint.id) (no vault FFI invoked)."
            previewStatusNote = msg
            return .success(msg)
        }

        if let onRollbackCheckpoint {
            let outcome = await onRollbackCheckpoint(checkpoint)
            guard modeTransitionGeneration == gen else {
                return .failure(MeshProtocolError.modeTransitionFenced)
            }
            switch outcome {
            case .success(let summary):
                isRunPaused = false
                lastDecisionError = nil
                meshStatusNote = summary
                SelfwareHaptics.milestoneVerified()
            case .failure(let error):
                lastDecisionError = error.localizedDescription
                meshStatusNote = "Checkpoint recovery failed: \(error.localizedDescription)"
                SelfwareHaptics.milestoneGuardrail()
            }
            return outcome
        }

        guard let client, let targetAppId = checkpoint.appId, !targetAppId.isEmpty else {
            let err = MeshProtocolError.invalidEndpoint(
                "No recoverable local vault snapshot bound to checkpoint '\(checkpoint.id)'."
            )
            lastDecisionError = err.localizedDescription
            meshStatusNote = err.localizedDescription
            SelfwareHaptics.milestoneGuardrail()
            return .failure(err)
        }

        let exec = backgroundExecutor
        do {
            let reverted = try await exec.run {
                try client.rollbackMicroApp(appId: targetAppId)
            }
            guard modeTransitionGeneration == gen else {
                return .failure(MeshProtocolError.modeTransitionFenced)
            }
            isRunPaused = false
            lastDecisionError = nil
            let summary = "Recovered \(reverted.name) to encrypted vault snapshot v\(reverted.version)."
            meshStatusNote = summary
            SelfwareHaptics.milestoneVerified()
            return .success(summary)
        } catch {
            guard modeTransitionGeneration == gen else {
                return .failure(MeshProtocolError.modeTransitionFenced)
            }
            lastDecisionError = error.localizedDescription
            meshStatusNote = "Checkpoint recovery failed: \(error.localizedDescription)"
            SelfwareHaptics.milestoneGuardrail()
            return .failure(error)
        }
    }

    // MARK: - Segregated Preview Sandbox Decision Handler (`P0 #3`)

    @discardableResult
    public func recordPreviewSandboxDecision(
        for approval: MobilePendingApproval,
        decision: String,
        modifyNote: String?
    ) -> ApprovalDecisionOutcome {
        guard isPreviewMode || approval.isLocalPreview else {
            SelfwareHaptics.milestoneGuardrail()
            lastApprovalErrorBanner = "SIGNING BLOCKED · Live remote approval refused in preview sandbox path."
            return .blockedPreviewCardInLiveQueue
        }
        previewApprovals.removeAll { $0.approvalId == approval.approvalId }
        if activeApprovalSheet?.approvalId == approval.approvalId {
            activeApprovalSheet = nil
        }
        let cleanNote = modifyNote?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let receipt: String
        switch decision {
        case "once":
            SelfwareHaptics.selection()
            receipt = "[PREVIEW ONLY] Simulated local demo 'once' on \(approval.toolName) (no remote mutation)."
        case "modify":
            SelfwareHaptics.selection()
            receipt = cleanNote.isEmpty
                ? "[PREVIEW ONLY] Simulated modify on \(approval.toolName) (no remote mutation)."
                : "[PREVIEW ONLY] Simulated modify on \(approval.toolName): \(cleanNote)"
        default:
            SelfwareHaptics.selection()
            receipt = "[PREVIEW ONLY] Simulated reject on \(approval.toolName) (no remote mutation)."
        }
        lastPreviewSandboxReceipt = receipt
        previewDecisionReceipt = receipt
        return .previewSandboxSimulated(receipt: receipt)
    }

    // MARK: - Mutually HMAC-Authenticated Pinned LAN Methods (`P0 #3` & `P0 #4`)

    /// Reconciles `200 OK (idempotentReplay == true)` or terminal `409` / `410` / `404` on `/decide` (`P0 #3`):
    /// Immediately runs a desktop-signed `GET /api/mesh/approvals` poll and evicts `approval.approvalId` into
    /// `.reconciled` ONLY if the signed poll succeeds and confirms the card is no longer pending on the desktop hub.
    private func reconcileTerminalApprovalViaSignedPoll(
        approval: MobilePendingApproval,
        preferHmacTransport: Bool,
        triggerLabel: String
    ) async -> String? {
        let pollResult: Result<[MobilePendingApproval], Error>
        if preferHmacTransport, let secret = pairedSessionSecret, secret.count >= 16 {
            switch await refreshFromDesktopMeshAsync(airGapHardLock: false) {
            case .success(let items):
                pollResult = .success(items)
            case .failure(let err):
                pollResult = .failure(err)
            }
        } else {
            pollResult = await pollDesktopApprovals(airGapHardLock: false)
        }

        guard case .success(let freshApprovals) = pollResult else {
            return nil
        }
        guard !freshApprovals.contains(where: { $0.approvalId == approval.approvalId }) else {
            return nil
        }

        consumedNonces.insert(approval.serverNonce)
        pendingApprovals.removeAll { $0.approvalId == approval.approvalId }
        if activeApprovalSheet?.approvalId == approval.approvalId {
            activeApprovalSheet = nil
        }
        approvalSubmissionStates[approval.approvalId] = .reconciled
        lastApprovalErrorBanner = nil
        lastDecisionError = nil
        let receipt = "Reconciled (\(triggerLabel), desktop-signed poll confirmed evicted): \(approval.toolName) (\(approval.approvalId.prefix(8)))"
        lastDecisionReceipt = receipt
        meshStatusNote = receipt
        SelfwareHaptics.selection()
        return receipt
    }

    @discardableResult
    public func submitLiveApprovalDecision(
        for approval: MobilePendingApproval,
        decision: String,
        modifyNote: String?,
        airGapHardLock: Bool
    ) async -> ApprovalDecisionOutcome {
        let gen = modeTransitionGeneration
        guard !approval.isLocalPreview else {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Preview card is forbidden in live remote approval queue."
            lastDecisionError = lastApprovalErrorBanner
            SelfwareHaptics.milestoneGuardrail()
            return .blockedPreviewCardInLiveQueue
        }
        guard !airGapHardLock, !transferPolicy.airGapHardLocked else {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Air-Gap Hard Lock is active."
            lastDecisionError = lastApprovalErrorBanner
            SelfwareHaptics.milestoneGuardrail()
            return .blockedAirGapLocked
        }
        guard MobilePendingApproval.isValidServerNonce(approval.serverNonce) else {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Missing or malformed server challenge nonce."
            lastDecisionError = lastApprovalErrorBanner
            SelfwareHaptics.milestoneGuardrail()
            return .blockedInvalidChallenge(reason: "Invalid or missing server_nonce")
        }
        guard !consumedNonces.contains(approval.serverNonce) else {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Replayed server challenge nonce rejected."
            lastDecisionError = lastApprovalErrorBanner
            SelfwareHaptics.milestoneGuardrail()
            return .blockedInvalidChallenge(reason: "Replayed server_nonce")
        }
        guard approval.hasValidCanonicalPayloadSha256 else {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Staged diff SHA-256 mismatch (fail-closed)."
            lastDecisionError = lastApprovalErrorBanner
            SelfwareHaptics.milestoneGuardrail()
            return .blockedInvalidChallenge(reason: "payload_sha256 mismatch")
        }
        guard hasVerifiedQrPinnedSession,
              let pinnedSession = qrPinnedMeshSession,
              let endpoint = pairedEndpoint?.trimmingCharacters(in: CharacterSet(charactersIn: "/ ")),
              endpoint.caseInsensitiveCompare(pinnedSession.endpoint) == .orderedSame,
              let sessionSecret = pairedSessionSecret,
              sessionSecret.count >= 16,
              let decideUrl = URL(string: "\(endpoint)/api/mesh/approvals/\(approval.approvalId)/decide")
        else {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Missing verified QR-pinned desktop LAN session."
            lastDecisionError = lastApprovalErrorBanner
            SelfwareHaptics.milestoneGuardrail()
            return .rejectedByServer(reason: "Missing QR-pinned paired LAN endpoint, desktop public key, or session key")
        }

        let canonicalDecision: String
        switch decision.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "once", "approve_once":
            canonicalDecision = "once"
        case "deny", "reject":
            canonicalDecision = "deny"
        default:
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Remote approvals commit strictly 'once' or 'deny'."
            lastDecisionError = lastApprovalErrorBanner
            SelfwareHaptics.milestoneGuardrail()
            return .blockedInvalidChallenge(reason: "Unsupported remote decision '\(decision)'")
        }

        let preflightNowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        guard approval.isWithinValidExpiryWindow(nowUnixMs: preflightNowMs) else {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Approval expired or missing valid expiry window."
            lastDecisionError = lastApprovalErrorBanner
            SelfwareHaptics.milestoneGuardrail()
            return .blockedInvalidChallenge(reason: "Approval expired before commit")
        }

        let rawAssertion = await hardwareApprovalSigner(approval, canonicalDecision, modifyNote)
        if let rawAssertion, (!rawAssertion.hardwareBacked || rawAssertion.injectedSoftwareSeed) {
            activeKeyProvenance = .keychainSoftware
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Non-hardware or seed-injected approval assertion rejected."
            lastDecisionError = lastApprovalErrorBanner
            SelfwareHaptics.milestoneGuardrail()
            return .blockedSigningFailed(reason: "Non-hardware or seed-injected assertion rejected")
        }
        if let rawAssertion,
           !HardwareApprovalKeyProvider.verifyAssertion(
               rawAssertion,
               approval: approval,
               decision: canonicalDecision,
               modifyNote: modifyNote
           )
        {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Hardware signature verification failed."
            lastDecisionError = lastApprovalErrorBanner
            SelfwareHaptics.milestoneGuardrail()
            return .blockedSigningFailed(reason: "Hardware signature verification failed")
        }

        // P0 #2: Strictly route ALL live approval decisions through `sw_mobile_decide_remote_approval` (`client.decideRemoteApproval`)!
        guard let client else {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Native substrate client required for sw_mobile_decide_remote_approval."
            lastDecisionError = lastApprovalErrorBanner
            SelfwareHaptics.milestoneGuardrail()
            return .blockedSigningFailed(reason: "Missing native substrate client for sw_mobile_decide_remote_approval")
        }

        let deviceId = pairedDeviceId
        let signer = biometricSigner
        let exec = backgroundExecutor
        let trimmedNonce = approval.biometricChallengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)

        let bodyData: Data
        do {
            let bioAssertion = try await signer.signApprovalAssertion(
                deviceId: deviceId,
                approval: approval,
                decision: canonicalDecision,
                timestampMs: preflightNowMs
            )
            guard modeTransitionGeneration == gen else {
                return .rejectedByServer(reason: MeshProtocolError.modeTransitionFenced.localizedDescription)
            }
            self.activeKeyProvenance = bioAssertion.provenance
            guard bioAssertion.provenance.isAllowedForRemoteApprovalRelease else {
                throw MeshProtocolError.untrustedBiometricKeyProvenance(bioAssertion.provenance)
            }
            guard let appAttestAssertion = bioAssertion.appAttestAssertionB64?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !appAttestAssertion.isEmpty,
                  Data(base64Encoded: appAttestAssertion)?.isEmpty == false
            else {
                throw MeshProtocolError.missingBiometricSignature(
                    "Apple App Attest assertion (app_attest_assertion_b64) is mandatory on both 'once' and 'deny'."
                )
            }
            let signedBundle = try await exec.run {
                try client.decideRemoteApproval(
                    approvalId: approval.approvalId,
                    payloadSha256: approval.payloadSha256,
                    decision: canonicalDecision,
                    biometricModality: bioAssertion.biometricModality,
                    deviceId: deviceId,
                    endpoint: endpoint,
                    timestampMs: preflightNowMs,
                    biometricChallengeNonce: trimmedNonce,
                    hardwareAssertion: bioAssertion
                )
            }
            guard modeTransitionGeneration == gen else {
                return .rejectedByServer(reason: MeshProtocolError.modeTransitionFenced.localizedDescription)
            }
            var wireBody = signedBundle.requestBody
            if let note = modifyNote, !note.isEmpty, wireBody["modify_note"] == nil {
                wireBody["modify_note"] = .string(note)
            }
            if wireBody["app_attest_assertion_b64"] == nil {
                wireBody["app_attest_assertion_b64"] = .string(appAttestAssertion)
            }
            bodyData = try JSONEncoder().encode(wireBody)
        } catch {
            guard modeTransitionGeneration == gen else {
                return .rejectedByServer(reason: MeshProtocolError.modeTransitionFenced.localizedDescription)
            }
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · \(error.localizedDescription)"
            lastDecisionError = lastApprovalErrorBanner
            SelfwareHaptics.milestoneGuardrail()
            return .blockedSigningFailed(reason: error.localizedDescription)
        }

        approvalSubmissionStates[approval.approvalId] = .submitting
        isSubmittingDecision = true
        defer { isSubmittingDecision = false }

        let transportResult = await transport.executeAuthenticatedRequest(
            url: decideUrl,
            method: "POST",
            body: bodyData,
            sessionSecret: sessionSecret,
            nonce: approval.serverNonce,
            approvalId: approval.approvalId,
            decision: canonicalDecision
        )
        guard modeTransitionGeneration == gen else {
            return .rejectedByServer(reason: MeshProtocolError.modeTransitionFenced.localizedDescription)
        }

        switch transportResult {
        case .failure(let err):
            await recordFailureNetworkOutcome(
                Self.transportFailureSocketOutcome(
                    purpose: "mesh_decide",
                    url: decideUrl,
                    method: "POST",
                    error: err
                ),
                viaNetworkController: false,
                generation: gen
            )
            if case .non2xxStatus(let code) = err, (code == 409 || code == 410 || code == 404) {
                if let reconciledReceipt = await reconcileTerminalApprovalViaSignedPoll(
                    approval: approval,
                    preferHmacTransport: true,
                    triggerLabel: "HTTP \(code)"
                ) {
                    return .reconciled(receipt: reconciledReceipt)
                }
            }
            approvalSubmissionStates[approval.approvalId] = .serverRejected
            lastApprovalErrorBanner = "SERVER REJECTED · \(err.localizedDescription)"
            lastDecisionError = lastApprovalErrorBanner
            SelfwareHaptics.milestoneGuardrail()
            return .rejectedByServer(reason: err.localizedDescription)

        case .success((let responseData, let httpResp, let plan)):
            let commitNowMs = UInt64(Date().timeIntervalSince1970 * 1000)
            let verifiedAck: MeshDecideAckEnvelope
            do {
                guard let rawResponseBody = String(data: responseData, encoding: .utf8),
                      !rawResponseBody.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                else {
                    throw MeshProtocolError.decideAckInvalid(
                        "Decide response body must be non-empty valid UTF-8 JSON."
                    )
                }
                verifiedAck = try MeshProtocolVerifier.parseAndVerifyMeshDecisionAck(
                    jsonData: responseData,
                    expectedDesktopPubkeyHex: pinnedSession.desktopPubkeyHex,
                    expectedApprovalId: approval.approvalId,
                    expectedDeviceId: deviceId,
                    expectedDecision: canonicalDecision,
                    expectedPayloadSha256: approval.payloadSha256,
                    expectedApprovalExpiresAtMs: approval.expiresAtUnixMs,
                    clientNowUnixMs: commitNowMs,
                    expectedCreatedAtUnixMs: approval.createdAtUnixMs
                )
                try verifiedAck.verifyForCommit(
                    expectedApproval: approval,
                    requestedDecision: canonicalDecision,
                    nowUnixMs: commitNowMs,
                    expectedDesktopPubkeyHex: pinnedSession.desktopPubkeyHex,
                    deviceId: deviceId
                )
                let headerEst = UInt64(max(64, decideUrl.path.utf8.count + 160))
                let bodyMeas = UInt64(bodyData.count)
                let decideOutcome = NetworkSocketOutcome(
                    purpose: "mesh_decide",
                    url: decideUrl.absoluteString,
                    resolvedIp: plan.measuredRemoteIp ?? plan.verifiedPrimaryIp,
                    method: "POST",
                    statusCode: httpResp.statusCode,
                    txBytes: headerEst + bodyMeas,
                    estimatedHeaderTxBytes: headerEst,
                    measuredBodyTxBytes: bodyMeas,
                    rxBytes: UInt64(responseData.count),
                    txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                    blocked: false,
                    hardLocked: false,
                    deviceId: deviceId,
                    desktopPublicKeyHex: verifiedAck.desktopPublicKeyHex,
                    desktopFingerprintHex: verifiedAck.desktopFingerprintHex,
                    desktopSignatureHex: verifiedAck.desktopSignatureHex,
                    tlsPeerCertificateSummary: plan.tlsPeerCertificateSummary,
                    decideResponseJson: rawResponseBody,
                    expectedApprovalId: approval.approvalId,
                    expectedDecision: canonicalDecision,
                    expectedPayloadSha256: approval.payloadSha256,
                    expectedApprovalExpiresAtMs: approval.expiresAtUnixMs,
                    clientNowUnixMs: commitNowMs
                )
                _ = try await recordCheckedNetworkOutcome(
                    decideOutcome,
                    viaNetworkController: false,
                    generation: gen,
                    requirePersistedLedger: true,
                    unpersistedError: MeshProtocolError.decideAckInvalid(
                        "Native recordNetworkOutcome unavailable; refusing unverified /decide ack."
                    )
                )
                guard modeTransitionGeneration == gen else {
                    throw MeshProtocolError.modeTransitionFenced
                }
            } catch {
                approvalSubmissionStates[approval.approvalId] = .serverRejected
                lastApprovalErrorBanner = "SERVER REJECTED · \(error.localizedDescription)"
                lastDecisionError = lastApprovalErrorBanner
                SelfwareHaptics.milestoneGuardrail()
                return .rejectedByServer(reason: error.localizedDescription)
            }

            if verifiedAck.idempotentReplay {
                if let reconciledReceipt = await reconcileTerminalApprovalViaSignedPoll(
                    approval: approval,
                    preferHmacTransport: true,
                    triggerLabel: "200 idempotent_replay"
                ) {
                    return .reconciled(receipt: reconciledReceipt)
                }
                let reason = "Idempotent replay ack could not be confirmed evicted by desktop-signed /api/mesh/approvals poll."
                approvalSubmissionStates[approval.approvalId] = .serverRejected
                lastApprovalErrorBanner = "SERVER REJECTED · \(reason)"
                lastDecisionError = lastApprovalErrorBanner
                SelfwareHaptics.milestoneGuardrail()
                return .rejectedByServer(reason: reason)
            }

            consumedNonces.insert(approval.serverNonce)
            approvalSubmissionStates[approval.approvalId] = .verifiedAccepted
            pendingApprovals.removeAll { $0.approvalId == approval.approvalId }
            if activeApprovalSheet?.approvalId == approval.approvalId {
                activeApprovalSheet = nil
            }
            lastApprovalErrorBanner = nil
            lastDecisionError = nil

            let receipt: String
            if canonicalDecision == "once" {
                SelfwareHaptics.milestoneVerified()
                receipt = "Approved once (HW-signed, TOCTOU & server MAC verified): \(approval.toolName) (\(approval.approvalId.prefix(8)))"
            } else {
                SelfwareHaptics.milestoneGuardrail()
                receipt = "Rejected (TOCTOU & server MAC verified): \(approval.toolName) (\(approval.approvalId.prefix(8)))"
            }
            lastDecisionReceipt = receipt
            return .verifiedAccepted(receipt: receipt)
        }
    }

    public func pairWithDesktopOverLanAsync(
        pairingUri: String,
        preSharedSecret: Data,
        airGapHardLock: Bool
    ) async -> Result<String, SovereignLanTransportError> {
        await pairWithDesktopLanNode(
            pairingUri: pairingUri,
            preSharedSecret: preSharedSecret,
            airGapHardLock: airGapHardLock
        )
    }

    /// Hardware-attested LAN pairing (`P0 #1a` & `P1 #9d`):
    /// Routes exclusively through `biometricSigner.enrollHardwareBiometricKey` -> `client.pairLanNode`
    /// (emitting nested `hardware_attestation` -> `request_body.biometric_hardware_attestation` + `biometric_key_bind_sig_hex`)
    /// + mutually authenticated transport + `MeshPairAckEnvelope.verifyDesktopAck` + native `recordNetworkOutcome`.
    public func pairWithDesktopLanNode(
        pairingUri: String,
        preSharedSecret: Data,
        airGapHardLock: Bool
    ) async -> Result<String, SovereignLanTransportError> {
        let gen = modeTransitionGeneration
        guard !airGapHardLock, !transferPolicy.airGapHardLocked else {
            SelfwareHaptics.milestoneGuardrail()
            return .failure(.airGapHardLocked)
        }
        guard preSharedSecret.count >= 16 else {
            SelfwareHaptics.milestoneGuardrail()
            return .failure(.missingPairedSessionKey)
        }
        let trimmed = pairingUri.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let outer = URLComponents(string: trimmed),
              outer.scheme?.lowercased() == "selfware",
              outer.host?.lowercased() == "mesh",
              outer.path == "/pair",
              let endpointRaw = outer.queryItems?.first(where: { $0.name == "endpoint" || $0.name == "ep" })?.value?
                  .trimmingCharacters(in: CharacterSet(charactersIn: "/ ")),
              !endpointRaw.isEmpty,
              let fallbackPairUrl = URL(string: "\(endpointRaw)/api/mesh/pair")
        else {
            SelfwareHaptics.milestoneGuardrail()
            return .failure(.validationFailed(.invalidHostSyntax(trimmed)))
        }

        // Require QR-pinned desktop Ed25519 public key (`pk` / `desktop_pubkey_hex`) in pairing QR URI!
        guard let rawDesktopPk = outer.queryItems?.first(where: { $0.name == "pk" || $0.name == "desktop_pubkey_hex" })?.value?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased(),
            MeshHexCodec.isValidLowerOrUpperHex(rawDesktopPk, byteCount: 32),
            let pkBytes = MeshHexCodec.decodeHex(rawDesktopPk)
        else {
            SelfwareHaptics.milestoneGuardrail()
            meshStatusNote = SovereignLanTransportError.missingQrPinnedSession.localizedDescription
            return .failure(.missingQrPinnedSession)
        }
        let computedFp = SovereignLanTranscriptAuthenticator.sha256Hex(pkBytes)
        if let rawFp = outer.queryItems?.first(where: { $0.name == "fp" || $0.name == "fingerprint" })?.value?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased(),
           !rawFp.isEmpty
        {
            guard rawFp.count >= 8, computedFp.hasPrefix(rawFp) else {
                SelfwareHaptics.milestoneGuardrail()
                meshStatusNote = SovereignLanTransportError.missingQrPinnedSession.localizedDescription
                return .failure(.missingQrPinnedSession)
            }
        }

        guard let client else {
            SelfwareHaptics.milestoneGuardrail()
            let msg = "Missing native substrate client for hardware-attested LAN pairing."
            lastDecisionError = msg
            meshStatusNote = msg
            return .failure(.networkFailure(msg))
        }

        let previousSession = self.qrPinnedMeshSession
        let previousEndpoint = self.pairedEndpoint
        let previousPk = self.pairedDesktopPublicKeyHex
        let previousFp = self.pairedDesktopFingerprintHex
        let previousSecret = self.pairedSessionSecret

        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let deviceId = pairedDeviceId
        let signer = biometricSigner
        let exec = backgroundExecutor

        let handshake: MeshPairHandshakeBundle
        let bodyData: Data
        do {
            let enrollment = try await signer.enrollHardwareBiometricKey(
                deviceId: deviceId,
                timestampMs: nowMs
            )
            guard modeTransitionGeneration == gen else {
                throw MeshProtocolError.modeTransitionFenced
            }
            self.activeKeyProvenance = enrollment.provenance
            guard enrollment.provenance.isAllowedForRemoteApprovalRelease else {
                throw MeshProtocolError.untrustedBiometricKeyProvenance(enrollment.provenance)
            }
            try enrollment.verifyPlatformAppAttestBinding(
                expectedDeviceId: deviceId,
                expectedPlatform: "ios"
            )
            handshake = try await exec.run {
                try client.pairLanNode(
                    pairingUri: trimmed,
                    deviceId: deviceId,
                    deviceName: "Selfware iOS",
                    platform: "ios",
                    timestampMs: nowMs,
                    hardwareEnrollment: enrollment
                )
            }
            guard modeTransitionGeneration == gen else {
                throw MeshProtocolError.modeTransitionFenced
            }
            guard case .string(let bindSig) = handshake.requestBody["biometric_key_bind_sig_hex"],
                  !bindSig.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  case .object = handshake.requestBody["biometric_hardware_attestation"]
            else {
                throw MeshProtocolError.desktopSignatureInvalid(
                    "sw_mobile_pair_lan_node did not emit biometric_key_bind_sig_hex and nested biometric_hardware_attestation."
                )
            }
            bodyData = try JSONEncoder().encode(handshake.requestBody)
        } catch {
            restoreOrClearPairedSessionAfterFailedRepair(
                previousSession: previousSession,
                previousEndpoint: previousEndpoint,
                previousPk: previousPk,
                previousFp: previousFp,
                previousSecret: previousSecret
            )
            SelfwareHaptics.milestoneGuardrail()
            lastDecisionError = error.localizedDescription
            meshStatusNote = error.localizedDescription
            if case MeshProtocolError.modeTransitionFenced = error {
                return .failure(.transferBlockedByAirGapPolicy)
            }
            return .failure(.networkFailure(error.localizedDescription))
        }

        let trimmedHandshakeEp = handshake.endpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/ "))
        guard !trimmedHandshakeEp.isEmpty,
              trimmedHandshakeEp.caseInsensitiveCompare(endpointRaw) == .orderedSame,
              handshake.desktopPublicKeyHex.caseInsensitiveCompare(rawDesktopPk) == .orderedSame
        else {
            restoreOrClearPairedSessionAfterFailedRepair(
                previousSession: previousSession,
                previousEndpoint: previousEndpoint,
                previousPk: previousPk,
                previousFp: previousFp,
                previousSecret: previousSecret
            )
            SelfwareHaptics.milestoneGuardrail()
            return .failure(.missingQrPinnedSession)
        }
        let rawPairUrl = handshake.pairUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        let pairUrl = (!rawPairUrl.isEmpty ? URL(string: rawPairUrl) : nil) ?? fallbackPairUrl

        let handshakeNonce = SovereignLanTranscriptAuthenticator.generateNonceHex()
        let response = await transport.executeAuthenticatedRequest(
            url: pairUrl,
            method: "POST",
            body: bodyData,
            sessionSecret: preSharedSecret,
            nonce: handshakeNonce,
            timestampMs: handshake.timestampMs
        )
        guard modeTransitionGeneration == gen else {
            restoreOrClearPairedSessionAfterFailedRepair(
                previousSession: previousSession,
                previousEndpoint: previousEndpoint,
                previousPk: previousPk,
                previousFp: previousFp,
                previousSecret: previousSecret
            )
            return .failure(.transferBlockedByAirGapPolicy)
        }

        switch response {
        case .failure(let err):
            await recordFailureNetworkOutcome(
                Self.transportFailureSocketOutcome(
                    purpose: "lan_pairing",
                    url: pairUrl,
                    method: "POST",
                    error: err
                ),
                viaNetworkController: false,
                generation: gen
            )
            restoreOrClearPairedSessionAfterFailedRepair(
                previousSession: previousSession,
                previousEndpoint: previousEndpoint,
                previousPk: previousPk,
                previousFp: previousFp,
                previousSecret: previousSecret
            )
            SelfwareHaptics.milestoneGuardrail()
            meshStatusNote = err.localizedDescription
            return .failure(err)

        case .success((let ackData, let httpResp, let plan)):
            let headerEstimate = UInt64(max(64, pairUrl.path.utf8.count + 160))
            let bodyMeasured = UInt64(bodyData.count)
            do {
                let ack: MeshPairAckEnvelope
                do {
                    ack = try JSONDecoder().decode(MeshPairAckEnvelope.self, from: ackData)
                    guard ack.desktopPublicKeyHex.caseInsensitiveCompare(rawDesktopPk) == .orderedSame else {
                        throw MeshProtocolError.desktopPublicKeyMismatch(
                            expected: rawDesktopPk,
                            actual: ack.desktopPublicKeyHex
                        )
                    }
                    try ack.verifyDesktopAck(expectedHandshake: handshake)
                } catch {
                    await recordFailureNetworkOutcome(
                        NetworkSocketOutcome(
                            purpose: "lan_pairing",
                            url: pairUrl.absoluteString,
                            resolvedIp: plan.measuredRemoteIp ?? plan.verifiedPrimaryIp,
                            method: "POST",
                            statusCode: httpResp.statusCode,
                            txBytes: headerEstimate + bodyMeasured,
                            estimatedHeaderTxBytes: headerEstimate,
                            measuredBodyTxBytes: bodyMeasured,
                            rxBytes: UInt64(ackData.count),
                            txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                            blocked: true,
                            blockReason: "invalid_desktop_ack",
                            hardLocked: false,
                            tlsPeerCertificateSummary: plan.tlsPeerCertificateSummary
                        ),
                        viaNetworkController: false,
                        generation: gen
                    )
                    throw error
                }

                let verifiedOutcome = NetworkSocketOutcome(
                    purpose: "lan_pairing_verified",
                    url: pairUrl.absoluteString,
                    resolvedIp: plan.measuredRemoteIp ?? plan.verifiedPrimaryIp,
                    method: "POST",
                    statusCode: httpResp.statusCode,
                    txBytes: headerEstimate + bodyMeasured,
                    estimatedHeaderTxBytes: headerEstimate,
                    measuredBodyTxBytes: bodyMeasured,
                    rxBytes: UInt64(ackData.count),
                    txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                    blocked: false,
                    hardLocked: false,
                    deviceId: handshake.deviceId,
                    devicePublicKeyHex: handshake.devicePublicKeyHex,
                    timestampMs: handshake.timestampMs,
                    desktopPublicKeyHex: ack.desktopPublicKeyHex,
                    desktopFingerprintHex: ack.desktopFingerprintHex,
                    desktopSignatureHex: ack.desktopSignatureHex,
                    tlsPeerCertificateSummary: plan.tlsPeerCertificateSummary
                )
                _ = try await recordCheckedNetworkOutcome(
                    verifiedOutcome,
                    viaNetworkController: false,
                    generation: gen,
                    requirePersistedLedger: true,
                    unpersistedError: MeshProtocolError.desktopSignatureInvalid(
                        "Native recordNetworkOutcome unavailable; refusing unpersisted desktop pairing ack."
                    )
                )
                guard modeTransitionGeneration == gen else {
                    throw MeshProtocolError.modeTransitionFenced
                }
                guard let durableSession = client.reloadNativePairedMeshSession(),
                      durableSession.isValidPinnedIdentity,
                      durableSession.desktopAckVerified
                else {
                    throw MeshProtocolError.desktopSignatureInvalid(
                        "Native vault did not confirm durable paired_mesh_session.desktop_ack_verified == true."
                    )
                }

                let verifiedFp = ack.desktopFingerprintHex.isEmpty
                    ? String(computedFp.prefix(16))
                    : ack.desktopFingerprintHex.lowercased()
                let canonicalId = PairedDesktopNodeSummary.canonicalNodeId(
                    endpoint: endpointRaw,
                    desktopPubkeyHex: ack.desktopPublicKeyHex.lowercased()
                )
                _ = self.sessionSecretStore.saveSecret(preSharedSecret, forNodeId: canonicalId)
                self.inMemorySessionSecretsByNodeId[canonicalId] = preSharedSecret
                self.qrPinnedMeshSession = QrPinnedMeshSession(
                    endpoint: endpointRaw,
                    desktopPubkeyHex: ack.desktopPublicKeyHex.lowercased(),
                    desktopFingerprintHex: verifiedFp,
                    deviceId: durableSession.deviceId.isEmpty ? deviceId : durableSession.deviceId,
                    pinnedAtUnixMs: durableSession.pinnedAtUnixMs,
                    desktopAckVerified: true
                )
                self.pairedEndpoint = endpointRaw
                self.pairedDesktopPublicKeyHex = ack.desktopPublicKeyHex.lowercased()
                self.pairedDesktopFingerprintHex = verifiedFp
                self.pairedSessionSecret = preSharedSecret
                let ackNodeLabel = ((try? JSONSerialization.jsonObject(with: ackData) as? [String: Any])?["node_id"] as? String)
                    ?? ack.hubId
                self.recordVerifiedPairedNode(
                    endpoint: endpointRaw,
                    desktopPubkeyHex: ack.desktopPublicKeyHex.lowercased(),
                    desktopFingerprintHex: verifiedFp,
                    displayName: ackNodeLabel,
                    inMemorySessionSecret: preSharedSecret
                )
                self.lastDecisionError = nil
                let summary = "Paired & mutually authenticated with \(endpointRaw) (pinned IP \(plan.verifiedPrimaryIp))."
                self.meshStatusNote = summary
                SelfwareHaptics.milestoneVerified()
                return .success(summary)
            } catch {
                restoreOrClearPairedSessionAfterFailedRepair(
                    previousSession: previousSession,
                    previousEndpoint: previousEndpoint,
                    previousPk: previousPk,
                    previousFp: previousFp,
                    previousSecret: previousSecret
                )
                SelfwareHaptics.milestoneGuardrail()
                self.lastDecisionError = error.localizedDescription
                self.meshStatusNote = error.localizedDescription
                if case MeshProtocolError.desktopPublicKeyMismatch = error {
                    return .failure(.missingQrPinnedSession)
                }
                if case MeshProtocolError.modeTransitionFenced = error {
                    return .failure(.transferBlockedByAirGapPolicy)
                }
                return .failure(.networkFailure(error.localizedDescription))
            }
        }
    }

    @discardableResult
    public func refreshFromDesktopMeshAsync(
        airGapHardLock: Bool
    ) async -> Result<[MobilePendingApproval], SovereignLanTransportError> {
        let gen = modeTransitionGeneration
        guard !airGapHardLock, !transferPolicy.airGapHardLocked else {
            meshStatusNote = "Air-Gap Hard Lock active — LAN polling disabled (0 B egress)."
            return .failure(.airGapHardLocked)
        }
        guard hasVerifiedQrPinnedSession,
              let pinnedSession = qrPinnedMeshSession,
              let endpoint = pairedEndpoint?.trimmingCharacters(in: CharacterSet(charactersIn: "/ ")),
              endpoint.caseInsensitiveCompare(pinnedSession.endpoint) == .orderedSame,
              let url = URL(string: "\(endpoint)/api/mesh/approvals")
        else {
            meshStatusNote = "No QR-pinned desktop LAN session active. Pair via QR in Models -> Desktop LAN."
            return .failure(.missingQrPinnedSession)
        }
        guard let sessionSecret = pairedSessionSecret, sessionSecret.count >= 16 else {
            SelfwareHaptics.milestoneGuardrail()
            meshStatusNote = "Blocked: missing paired session key for mutual LAN authentication."
            return .failure(.missingPairedSessionKey)
        }

        let requestTimestampMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let pollDeviceId = pinnedSession.deviceId.isEmpty ? pairedDeviceId : pinnedSession.deviceId
        var pollHeaders: [String: String] = [
            MeshSignedPollHeaders.headerDevice: pollDeviceId,
            MeshSignedPollHeaders.headerTimestamp: String(requestTimestampMs),
        ]
        if let client {
            do {
                let exec = backgroundExecutor
                let signedPoll = try await exec.run {
                    try client.signMeshPollHeaders(
                        endpoint: endpoint,
                        deviceId: pollDeviceId,
                        timestampMs: requestTimestampMs
                    )
                }
                guard modeTransitionGeneration == gen else {
                    return .failure(.transferBlockedByAirGapPolicy)
                }
                for (k, v) in signedPoll.httpHeaders {
                    pollHeaders[k] = v
                }
            } catch {
                SelfwareHaptics.milestoneGuardrail()
                meshStatusNote = "Blocked: failed to sign poll headers (\(error.localizedDescription))."
                return .failure(.networkFailure(error.localizedDescription))
            }
        }

        let requestNonce = SovereignLanTranscriptAuthenticator.generateNonceHex()
        let outcome = await transport.executeAuthenticatedRequest(
            url: url,
            method: "GET",
            body: nil,
            sessionSecret: sessionSecret,
            nonce: requestNonce,
            timestampMs: requestTimestampMs,
            extraHeaders: pollHeaders
        )
        guard modeTransitionGeneration == gen else {
            return .failure(.transferBlockedByAirGapPolicy)
        }

        switch outcome {
        case .failure(let err):
            if client != nil {
                await recordFailureNetworkOutcome(
                    Self.transportFailureSocketOutcome(
                        purpose: "mesh_poll",
                        url: url,
                        method: "GET",
                        error: err
                    ),
                    viaNetworkController: false,
                    generation: gen
                )
            }
            SelfwareHaptics.milestoneGuardrail()
            meshStatusNote = err.localizedDescription
            return .failure(err)

        case .success((let data, let httpResp, let plan)):
            // 1. Inspect raw approval items first so tampered `payload_sha256` / `server_nonce` is surfaced explicitly.
            struct RawApprovalsProbe: Decodable {
                let approvals: [MobilePendingApproval]
            }
            let preflightItems: [MobilePendingApproval]? =
                (try? JSONDecoder().decode(RawApprovalsProbe.self, from: data).approvals)
                ?? (try? JSONDecoder().decode([MobilePendingApproval].self, from: data))
            if let preflightItems {
                for item in preflightItems {
                    if item.isLocalPreview
                        || item.approvalId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                        || !MobilePendingApproval.isValidServerNonce(item.serverNonce)
                        || !item.hasValidCanonicalPayloadSha256
                    {
                        SelfwareHaptics.milestoneGuardrail()
                        meshStatusNote = "Blocked tampered approval '\(item.approvalId)' (invalid nonce or payload_sha256)."
                        return .failure(.tamperedApprovalPayload(item.approvalId))
                    }
                }
            }

            // 2. P0 #3, P1 #9c & Senior Review Item #3: Unconditionally require canonical `MeshApprovalsPollEnvelope`
            // (`cloud_bytes_sent == 0`) AND verified Ed25519 `desktop_signature_hex` over `selfware-mesh-poll-ack:v1:...`
            // (`requireEnvelopeSignature: true`), delegating to native `recordNetworkOutcome`!
            let envelope: MeshApprovalsPollEnvelope
            do {
                guard let rawPollBody = String(data: data, encoding: .utf8),
                      !rawPollBody.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                else {
                    throw MeshProtocolError.desktopSignatureInvalid(
                        "Approvals poll response body must be non-empty valid UTF-8 JSON."
                    )
                }
                envelope = try MeshProtocolVerifier.parseAndVerifyMeshPollResponse(
                    jsonData: data,
                    expectedDesktopPubkeyHex: pinnedSession.desktopPubkeyHex,
                    expectedDeviceId: pollDeviceId,
                    expectedRequestTimestampMs: requestTimestampMs,
                    requireEnvelopeSignature: true
                )
                if client != nil {
                    let headerEst = UInt64(max(64, url.path.utf8.count + 160))
                    let pollOutcome = NetworkSocketOutcome(
                        purpose: "mesh_poll",
                        url: url.absoluteString,
                        resolvedIp: plan.measuredRemoteIp ?? plan.verifiedPrimaryIp,
                        method: "GET",
                        statusCode: httpResp.statusCode,
                        txBytes: headerEst,
                        estimatedHeaderTxBytes: headerEst,
                        measuredBodyTxBytes: 0,
                        rxBytes: UInt64(data.count),
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: false,
                        hardLocked: false,
                        deviceId: pollDeviceId,
                        desktopPublicKeyHex: envelope.desktopPublicKeyHex,
                        desktopFingerprintHex: envelope.desktopFingerprintHex,
                        desktopSignatureHex: envelope.desktopSignatureHex,
                        tlsPeerCertificateSummary: plan.tlsPeerCertificateSummary,
                        pollResponseJson: rawPollBody,
                        expectedPollRequestTimestampMs: requestTimestampMs
                    )
                    _ = try await recordCheckedNetworkOutcome(
                        pollOutcome,
                        viaNetworkController: false,
                        generation: gen,
                        requirePersistedLedger: true,
                        unpersistedError: MeshProtocolError.desktopSignatureInvalid(
                            "Native recordNetworkOutcome unavailable; refusing unpersisted desktop approvals poll."
                        )
                    )
                    guard modeTransitionGeneration == gen else {
                        throw MeshProtocolError.modeTransitionFenced
                    }
                }
            } catch {
                SelfwareHaptics.milestoneGuardrail()
                meshStatusNote = "Rejected unsigned or invalid-signature approvals poll: \(error.localizedDescription)"
                return .failure(.networkFailure(error.localizedDescription))
            }

            let decoded = envelope.approvals
            self.pendingApprovals = decoded
            for item in decoded where self.approvalSubmissionStates[item.approvalId] == nil {
                self.approvalSubmissionStates[item.approvalId] = .pending
            }
            self.meshStatusNote = "Synced \(decoded.count) verified approval(s) from \(plan.verifiedPrimaryIp)."
            if !decoded.isEmpty {
                SelfwareHaptics.milestoneApproval()
            }
            return .success(decoded)
        }
    }

    // MARK: - Real Desktop DeviceMeshHub Pairing (`POST /api/mesh/pair`)

    public func pairDesktopNode(
        pairingUri: String,
        deviceName: String = "Selfware iOS"
    ) async -> Result<MeshPairAckEnvelope, Error> {
        let gen = modeTransitionGeneration
        guard !isPreviewMode else {
            let err = MeshProtocolError.invalidEndpoint(
                "Preview Sandbox Mode is active. Disable Preview Mode before pairing a real desktop node."
            )
            previewStatusNote = err.localizedDescription
            return .failure(err)
        }

        guard !networkController.isHardLocked else {
            let err = MeshProtocolError.airGapHardLocked
            lastDecisionError = err.localizedDescription
            meshStatusNote = err.localizedDescription
            SelfwareHaptics.milestoneGuardrail()
            return .failure(err)
        }

        guard let client else {
            let err = SelfwareCoreError.handleDestroyed
            lastDecisionError = err.localizedDescription
            meshStatusNote = err.localizedDescription
            SelfwareHaptics.milestoneGuardrail()
            return .failure(err)
        }

        isPairingInFlight = true
        lastDecisionError = nil
        defer { isPairingInFlight = false }

        let previousSession = self.qrPinnedMeshSession
        let previousEndpoint = self.pairedEndpoint
        let previousPk = self.pairedDesktopPublicKeyHex
        let previousFp = self.pairedDesktopFingerprintHex
        let previousSecret = self.pairedSessionSecret

        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let deviceId = pairedDeviceId
        let signer = biometricSigner
        let net = networkController
        let exec = backgroundExecutor

        do {
            // P1 #5: Parse & require QR-pinned desktop Ed25519 public key + endpoint BEFORE enrollment or network I/O!
            let parsedQr = try await exec.run {
                try client.meshParsePairingUri(pairingUri, unixMs: nowMs)
            }
            guard modeTransitionGeneration == gen else {
                throw MeshProtocolError.modeTransitionFenced
            }
            let pinnedQrEndpoint = parsedQr.endpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/ "))
            let pinnedQrDesktopPk = parsedQr.desktopPublicKeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            guard !pinnedQrEndpoint.isEmpty,
                  MeshHexCodec.isValidLowerOrUpperHex(pinnedQrDesktopPk, byteCount: 32)
            else {
                throw MeshProtocolError.missingQrPinnedSession(
                    "QR pairing URI must contain a valid sovereign LAN endpoint and 64-hex desktop Ed25519 public key."
                )
            }

            let extractedQrSecret = Self.extractPairedSessionSecret(fromPairingUri: pairingUri)

            let enrollment = try await signer.enrollHardwareBiometricKey(
                deviceId: deviceId,
                timestampMs: nowMs
            )
            guard modeTransitionGeneration == gen else {
                throw MeshProtocolError.modeTransitionFenced
            }
            self.activeKeyProvenance = enrollment.provenance
            guard enrollment.provenance.isAllowedForRemoteApprovalRelease else {
                throw MeshProtocolError.untrustedBiometricKeyProvenance(enrollment.provenance)
            }
            // P0 #1 & P0 #2: Enforce genuine DCAppAttestService CBOR binding (`apple_app_attest_cbor_v1`) + approval key binding!
            try enrollment.verifyPlatformAppAttestBinding(
                expectedDeviceId: deviceId,
                expectedPlatform: "ios"
            )

            let handshake = try await exec.run {
                try client.pairLanNode(
                    pairingUri: pairingUri,
                    deviceId: deviceId,
                    deviceName: deviceName,
                    platform: "ios",
                    timestampMs: nowMs,
                    hardwareEnrollment: enrollment
                )
            }
            guard modeTransitionGeneration == gen else {
                throw MeshProtocolError.modeTransitionFenced
            }

            let trimmedEndpoint = handshake.endpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/ "))
            let rawPairUrl = handshake.pairUrl.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                ? "\(trimmedEndpoint)/api/mesh/pair"
                : handshake.pairUrl.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmedEndpoint.isEmpty,
                  trimmedEndpoint.caseInsensitiveCompare(pinnedQrEndpoint) == .orderedSame,
                  handshake.desktopPublicKeyHex.caseInsensitiveCompare(pinnedQrDesktopPk) == .orderedSame,
                  let pairUrl = URL(string: rawPairUrl)
            else {
                throw MeshProtocolError.missingQrPinnedSession(
                    "Handshake output diverged from QR-pinned endpoint or desktop Ed25519 public key."
                )
            }

            // P0 #1: Send `handshake.requestBody` directly from `sw_mobile_pair_lan_node` (requiring Ed25519
            // `biometric_key_bind_sig_hex` and nested `biometric_hardware_attestation` matching Desktop `PairDeviceRequest`)!
            guard case .string(let bindSig) = handshake.requestBody["biometric_key_bind_sig_hex"],
                  !bindSig.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  case .object = handshake.requestBody["biometric_hardware_attestation"]
            else {
                throw MeshProtocolError.desktopSignatureInvalid(
                    "Handshake requestBody lacks native Ed25519 biometric_key_bind_sig_hex or nested biometric_hardware_attestation."
                )
            }
            let bodyData = try JSONEncoder().encode(handshake.requestBody)

            // P1 #5: `recordOutcomeOnCompletion: false` so HTTP TX+RX and desktop ack verification are recorded ONCE.
            let response = try await net.performMeshRequest(
                url: pairUrl,
                method: "POST",
                body: bodyData,
                purpose: "lan_pairing",
                recordOutcomeOnCompletion: false
            )
            guard modeTransitionGeneration == gen else {
                throw MeshProtocolError.modeTransitionFenced
            }

            guard (200..<300).contains(response.statusCode) else {
                let detail = Self.extractWireErrorDetail(from: response.body)
                await recordFailureNetworkOutcome(
                    NetworkSocketOutcome(
                        purpose: "lan_pairing",
                        url: pairUrl.absoluteString,
                        resolvedIp: response.resolvedIp,
                        method: "POST",
                        statusCode: response.statusCode,
                        txBytes: response.txBytes,
                        estimatedHeaderTxBytes: response.estimatedHeaderTxBytes,
                        measuredBodyTxBytes: response.measuredBodyTxBytes,
                        rxBytes: response.rxBytes,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: false,
                        blockReason: "http_status_\(response.statusCode)",
                        hardLocked: false,
                        tlsPeerCertificateSummary: response.tlsPeerCertificateSummary
                    ),
                    viaNetworkController: true,
                    generation: gen
                )
                throw MeshProtocolError.httpStatusRejected(response.statusCode, detail: detail)
            }

            let ack: MeshPairAckEnvelope
            do {
                ack = try JSONDecoder().decode(MeshPairAckEnvelope.self, from: response.body)
                guard ack.desktopPublicKeyHex.caseInsensitiveCompare(pinnedQrDesktopPk) == .orderedSame else {
                    throw MeshProtocolError.desktopPublicKeyMismatch(
                        expected: pinnedQrDesktopPk,
                        actual: ack.desktopPublicKeyHex
                    )
                }
                try ack.verifyDesktopAck(expectedHandshake: handshake)
            } catch {
                await recordFailureNetworkOutcome(
                    NetworkSocketOutcome(
                        purpose: "lan_pairing",
                        url: pairUrl.absoluteString,
                        resolvedIp: response.resolvedIp,
                        method: "POST",
                        statusCode: response.statusCode,
                        txBytes: response.txBytes,
                        estimatedHeaderTxBytes: response.estimatedHeaderTxBytes,
                        measuredBodyTxBytes: response.measuredBodyTxBytes,
                        rxBytes: response.rxBytes,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: true,
                        blockReason: "invalid_desktop_ack",
                        hardLocked: false,
                        tlsPeerCertificateSummary: response.tlsPeerCertificateSummary
                    ),
                    viaNetworkController: true,
                    generation: gen
                )
                throw error
            }

            let verifiedOutcome = NetworkSocketOutcome(
                purpose: "lan_pairing_verified",
                url: pairUrl.absoluteString,
                resolvedIp: response.resolvedIp,
                method: "POST",
                statusCode: response.statusCode,
                txBytes: response.txBytes,
                estimatedHeaderTxBytes: response.estimatedHeaderTxBytes,
                measuredBodyTxBytes: response.measuredBodyTxBytes,
                rxBytes: response.rxBytes,
                txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                blocked: false,
                hardLocked: false,
                deviceId: handshake.deviceId,
                devicePublicKeyHex: handshake.devicePublicKeyHex,
                timestampMs: handshake.timestampMs,
                desktopPublicKeyHex: ack.desktopPublicKeyHex,
                desktopFingerprintHex: ack.desktopFingerprintHex,
                desktopSignatureHex: ack.desktopSignatureHex,
                tlsPeerCertificateSummary: response.tlsPeerCertificateSummary
            )
            // P0 #1, P1 #7 & #8: Require native `sw_mobile_record_network_outcome` to succeed AND `reloadNativePairedMeshSession()`
            // to confirm durable `paired_mesh_session.desktop_ack_verified == true` BEFORE promoting `qrPinnedMeshSession`!
            _ = try await recordCheckedNetworkOutcome(
                verifiedOutcome,
                viaNetworkController: true,
                generation: gen,
                requirePersistedLedger: true,
                unpersistedError: MeshProtocolError.desktopSignatureInvalid(
                    "Native recordNetworkOutcome unavailable; refusing unpersisted desktop pairing ack."
                )
            )
            guard modeTransitionGeneration == gen else {
                throw MeshProtocolError.modeTransitionFenced
            }
            guard let durableSession = client.reloadNativePairedMeshSession(),
                  durableSession.isValidPinnedIdentity,
                  durableSession.desktopAckVerified
            else {
                throw MeshProtocolError.desktopSignatureInvalid(
                    "Native vault did not confirm durable paired_mesh_session.desktop_ack_verified == true."
                )
            }

            let cleanAckPk = ack.desktopPublicKeyHex.lowercased()
            let cleanAckFp = ack.desktopFingerprintHex.isEmpty
                ? parsedQr.fingerprint.lowercased()
                : ack.desktopFingerprintHex.lowercased()
            let canonicalId = PairedDesktopNodeSummary.canonicalNodeId(
                endpoint: trimmedEndpoint,
                desktopPubkeyHex: cleanAckPk
            )
            if let extractedQrSecret, extractedQrSecret.count >= 16 {
                _ = self.sessionSecretStore.saveSecret(extractedQrSecret, forNodeId: canonicalId)
                self.inMemorySessionSecretsByNodeId[canonicalId] = extractedQrSecret
                self.pairedSessionSecret = extractedQrSecret
            } else {
                let reloaded = self.sessionSecretStore.loadSecret(forNodeId: canonicalId)
                    ?? self.inMemorySessionSecretsByNodeId[canonicalId]
                self.pairedSessionSecret = reloaded
            }
            self.qrPinnedMeshSession = QrPinnedMeshSession(
                endpoint: trimmedEndpoint,
                desktopPubkeyHex: cleanAckPk,
                desktopFingerprintHex: cleanAckFp,
                deviceId: durableSession.deviceId.isEmpty ? deviceId : durableSession.deviceId,
                pinnedAtUnixMs: durableSession.pinnedAtUnixMs,
                desktopAckVerified: true
            )
            self.pairedEndpoint = trimmedEndpoint
            self.pairedDesktopPublicKeyHex = cleanAckPk
            self.pairedDesktopFingerprintHex = cleanAckFp
            self.recordVerifiedPairedNode(
                endpoint: trimmedEndpoint,
                desktopPubkeyHex: cleanAckPk,
                desktopFingerprintHex: cleanAckFp,
                inMemorySessionSecret: self.pairedSessionSecret
            )
            self.lastDecisionError = nil
            self.meshStatusNote =
                "Verified LAN pair with \(trimmedEndpoint) (desktop fp \(ack.desktopFingerprintHex.prefix(12))…)"
            SelfwareHaptics.milestoneVerified()
            return .success(ack)
        } catch {
            // P1 #9d: Restore previous verified session ONLY if native `"paired_mesh_session"` confirms `desktop_ack_verified == true`!
            restoreOrClearPairedSessionAfterFailedRepair(
                previousSession: previousSession,
                previousEndpoint: previousEndpoint,
                previousPk: previousPk,
                previousFp: previousFp,
                previousSecret: previousSecret
            )
            if case MeshProtocolError.modeTransitionFenced = error {
                return .failure(error)
            }
            self.lastDecisionError = error.localizedDescription
            self.meshStatusNote = "Pairing failed: \(error.localizedDescription)"
            SelfwareHaptics.milestoneGuardrail()
            return .failure(error)
        }
    }

    // MARK: - Real Signed Polling (`GET /api/mesh/approvals`)

    public func refreshFromDesktopMesh(airGapHardLock: Bool) {
        if isPreviewMode {
            previewStatusNote = "Preview sandbox active — demo fixtures shown (0 LAN bytes)."
            return
        }
        if hasMutualHmacPairedSession && client == nil {
            Task { @MainActor in
                _ = await self.refreshFromDesktopMeshAsync(airGapHardLock: airGapHardLock)
            }
            return
        }
        if airGapHardLock || networkController.isHardLocked {
            meshStatusNote = "Air-Gap Hard Lock active — LAN polling disabled."
            return
        }
        guard hasVerifiedQrPinnedSession else {
            meshStatusNote = "No verified QR-pinned desktop LAN node paired. Pair in Models -> Desktop LAN."
            return
        }
        Task { @MainActor in
            _ = await self.pollDesktopApprovals(airGapHardLock: airGapHardLock)
        }
    }

    @discardableResult
    public func pollDesktopApprovals(
        airGapHardLock: Bool = false
    ) async -> Result<[MobilePendingApproval], Error> {
        let gen = modeTransitionGeneration
        if isPreviewMode {
            previewStatusNote = "Preview sandbox active — demo fixtures shown (0 LAN bytes)."
            return .success(previewApprovals)
        }
        guard !airGapHardLock, !networkController.isHardLocked else {
            let err = MeshProtocolError.airGapHardLocked
            meshStatusNote = "Air-Gap Hard Lock active — LAN polling disabled."
            return .failure(err)
        }
        guard hasVerifiedQrPinnedSession,
              let pinnedSession = qrPinnedMeshSession,
              let rawEndpoint = pairedEndpoint?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawEndpoint.isEmpty
        else {
            let err = MeshProtocolError.missingQrPinnedSession(
                "Refusing desktop approval poll without an active verified QR-pinned session."
            )
            meshStatusNote = "No verified QR-pinned desktop LAN node paired. Pair in Models -> Desktop LAN."
            return .failure(err)
        }
        let cleanBase = rawEndpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard cleanBase.caseInsensitiveCompare(pinnedSession.endpoint) == .orderedSame,
              let url = URL(string: "\(cleanBase)/api/mesh/approvals")
        else {
            let err = MeshProtocolError.invalidEndpoint(rawEndpoint)
            lastDecisionError = err.localizedDescription
            meshStatusNote = err.localizedDescription
            return .failure(err)
        }
        guard let client else {
            let err = SelfwareCoreError.handleDestroyed
            lastDecisionError = err.localizedDescription
            meshStatusNote = err.localizedDescription
            return .failure(err)
        }

        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let deviceId = pairedDeviceId
        let net = networkController
        let exec = backgroundExecutor

        do {
            let signedHeaders = try await exec.run {
                try client.signMeshPollHeaders(
                    endpoint: cleanBase,
                    deviceId: deviceId,
                    timestampMs: nowMs
                )
            }
            guard modeTransitionGeneration == gen else {
                throw MeshProtocolError.modeTransitionFenced
            }
            let response = try await net.performMeshRequest(
                url: url,
                method: "GET",
                headers: signedHeaders.httpHeaders,
                body: nil,
                purpose: "mesh_poll",
                recordOutcomeOnCompletion: false
            )
            guard modeTransitionGeneration == gen else {
                throw MeshProtocolError.modeTransitionFenced
            }
            guard (200..<300).contains(response.statusCode) else {
                let detail = Self.extractWireErrorDetail(from: response.body)
                await recordFailureNetworkOutcome(
                    NetworkSocketOutcome(
                        purpose: "mesh_poll",
                        url: url.absoluteString,
                        resolvedIp: response.resolvedIp,
                        method: "GET",
                        statusCode: response.statusCode,
                        txBytes: response.txBytes,
                        estimatedHeaderTxBytes: response.estimatedHeaderTxBytes,
                        measuredBodyTxBytes: response.measuredBodyTxBytes,
                        rxBytes: response.rxBytes,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: false,
                        blockReason: "http_status_\(response.statusCode)",
                        hardLocked: false,
                        tlsPeerCertificateSummary: response.tlsPeerCertificateSummary
                    ),
                    viaNetworkController: true,
                    generation: gen
                )
                throw MeshProtocolError.httpStatusRejected(response.statusCode, detail: detail)
            }

            guard let rawPollBody = String(data: response.body, encoding: .utf8),
                  !rawPollBody.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            else {
                throw MeshProtocolError.desktopSignatureInvalid(
                    "Approvals poll response body must be non-empty valid UTF-8 JSON."
                )
            }
            // P0 #3, P1 #8 & Senior Review Item #3: Unconditionally require valid Ed25519 `desktop_signature_hex`
            // over `selfware-mesh-poll-ack:v1:...` bound to `requestTimestampMs` and `approvalsDigestSha256`
            // (`requireEnvelopeSignature: true`), AND delegate to native `sw_mobile_record_network_outcome`!
            let envelope = try MeshProtocolVerifier.parseAndVerifyMeshPollResponse(
                jsonData: response.body,
                expectedDesktopPubkeyHex: pinnedSession.desktopPubkeyHex,
                expectedDeviceId: signedHeaders.deviceId,
                expectedRequestTimestampMs: signedHeaders.timestampMs,
                requireEnvelopeSignature: true
            )
            let decodedApprovals = envelope.approvals
            for item in decodedApprovals {
                if item.isLocalPreview
                    || item.approvalId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                    || !MeshHexCodec.isValidLowerOrUpperHex(item.payloadSha256, byteCount: 32)
                    || !MeshHexCodec.isValidMeshSlug(item.biometricChallengeNonce.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(), minLen: 8, maxLen: 128)
                {
                    throw MeshProtocolError.invalidApprovalCard(
                        "Polled approval '\(item.approvalId)' failed integrity or nonce validation."
                    )
                }
            }
            let verifiedPollOutcome = NetworkSocketOutcome(
                purpose: "mesh_poll",
                url: url.absoluteString,
                resolvedIp: response.resolvedIp,
                method: "GET",
                statusCode: response.statusCode,
                txBytes: response.txBytes,
                estimatedHeaderTxBytes: response.estimatedHeaderTxBytes,
                measuredBodyTxBytes: response.measuredBodyTxBytes,
                rxBytes: response.rxBytes,
                txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                blocked: false,
                hardLocked: false,
                deviceId: signedHeaders.deviceId,
                desktopPublicKeyHex: envelope.desktopPublicKeyHex,
                desktopFingerprintHex: envelope.desktopFingerprintHex,
                desktopSignatureHex: envelope.desktopSignatureHex,
                tlsPeerCertificateSummary: response.tlsPeerCertificateSummary,
                pollResponseJson: rawPollBody,
                expectedPollRequestTimestampMs: signedHeaders.timestampMs
            )
            _ = try await recordCheckedNetworkOutcome(
                verifiedPollOutcome,
                viaNetworkController: true,
                generation: gen,
                requirePersistedLedger: true,
                unpersistedError: MeshProtocolError.desktopSignatureInvalid(
                    "Native recordNetworkOutcome unavailable; refusing unpersisted desktop approvals poll."
                )
            )
            guard modeTransitionGeneration == gen else {
                throw MeshProtocolError.modeTransitionFenced
            }
            let decodedCount = envelope.count
            self.pendingApprovals = decodedApprovals
            for item in decodedApprovals where self.approvalSubmissionStates[item.approvalId] == nil {
                self.approvalSubmissionStates[item.approvalId] = .pending
            }
            self.lastDecisionError = nil
            self.meshStatusNote = "Synced \(decodedCount) live approval(s) from \(url.host ?? "LAN")."
            if !decodedApprovals.isEmpty {
                SelfwareHaptics.milestoneApproval()
            }
            return .success(decodedApprovals)
        } catch {
            if case MeshProtocolError.modeTransitionFenced = error {
                return .failure(error)
            }
            self.lastDecisionError = error.localizedDescription
            self.meshStatusNote = "Approval sync failed: \(error.localizedDescription)"
            SelfwareHaptics.milestoneGuardrail()
            return .failure(error)
        }
    }

    // MARK: - Transactional Hardware-Backed Remote Decisions (`POST /api/mesh/approvals/:id/decide`)

    @discardableResult
    public func submitApprovalDecision(
        for approval: MobilePendingApproval,
        decision: String,
        modifyNote: String? = nil
    ) async -> Result<MeshDecideAckEnvelope, Error> {
        let gen = modeTransitionGeneration
        if isPreviewMode {
            _ = recordPreviewSandboxDecision(for: approval, decision: decision, modifyNote: modifyNote)
            let previewAck = MeshDecideAckEnvelope(
                status: "decided",
                approvalId: approval.approvalId,
                decision: decision,
                permissionAnswer: decision,
                payloadSha256: approval.payloadSha256,
                toctouVerified: false,
                biometricKeySignatureValid: false,
                hardwareAttestationVerified: false,
                biometricVerified: false
            )
            return .success(previewAck)
        }

        isSubmittingDecision = true
        approvalSubmissionStates[approval.approvalId] = .submitting
        lastDecisionError = nil
        lastApprovalErrorBanner = nil
        defer { isSubmittingDecision = false }

        guard !approval.isLocalPreview else {
            let err = MeshProtocolError.invalidApprovalCard("Preview sandbox card is forbidden in live approval commit path.")
            failDecisionKeepingPending(approvalId: approval.approvalId, error: err)
            return .failure(err)
        }

        let canonicalDecision: String
        switch decision.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "once", "approve_once":
            canonicalDecision = "once"
        case "deny", "reject":
            canonicalDecision = "deny"
        default:
            let err = MeshProtocolError.decideAckInvalid(
                "Desktop mesh only commits transactional 'once' (hardware biometric) or 'deny'; approval kept pending."
            )
            failDecisionKeepingPending(approvalId: approval.approvalId, error: err)
            return .failure(err)
        }

        guard !networkController.isHardLocked else {
            let err = MeshProtocolError.airGapHardLocked
            failDecisionKeepingPending(approvalId: approval.approvalId, error: err)
            return .failure(err)
        }

        guard hasVerifiedQrPinnedSession,
              let pinnedSession = qrPinnedMeshSession,
              let rawEndpoint = pairedEndpoint?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawEndpoint.isEmpty
        else {
            let err = MeshProtocolError.missingQrPinnedSession(
                "Refusing remote approval decision without an active verified QR-pinned session."
            )
            failDecisionKeepingPending(approvalId: approval.approvalId, error: err)
            return .failure(err)
        }

        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        guard approval.isWithinValidExpiryWindow(nowUnixMs: nowMs) else {
            let err = MeshProtocolError.approvalExpired(
                expiresAtMs: approval.expiresAtUnixMs,
                nowMs: nowMs
            )
            failDecisionKeepingPending(approvalId: approval.approvalId, error: err)
            return .failure(err)
        }

        let trimmedNonce = approval.biometricChallengeNonce
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        guard MeshHexCodec.isValidMeshSlug(trimmedNonce, minLen: 8, maxLen: 128) else {
            let err = MeshProtocolError.missingBiometricChallengeNonce
            failDecisionKeepingPending(approvalId: approval.approvalId, error: err)
            return .failure(err)
        }

        guard MeshHexCodec.isValidLowerOrUpperHex(approval.payloadSha256, byteCount: 32) else {
            let err = MeshProtocolError.invalidApprovalCard("payload_sha256 must be 64 hex chars.")
            failDecisionKeepingPending(approvalId: approval.approvalId, error: err)
            return .failure(err)
        }

        guard let client else {
            let err = SelfwareCoreError.handleDestroyed
            failDecisionKeepingPending(approvalId: approval.approvalId, error: err)
            return .failure(err)
        }

        let cleanBase = rawEndpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard cleanBase.caseInsensitiveCompare(pinnedSession.endpoint) == .orderedSame,
              let decideUrl = URL(string: "\(cleanBase)/api/mesh/approvals/\(approval.approvalId)/decide")
        else {
            let err = MeshProtocolError.invalidEndpoint(rawEndpoint)
            failDecisionKeepingPending(approvalId: approval.approvalId, error: err)
            return .failure(err)
        }

        let deviceId = pairedDeviceId
        let signer = biometricSigner
        let net = networkController
        let exec = backgroundExecutor

        do {
            let assertion = try await signer.signApprovalAssertion(
                deviceId: deviceId,
                approval: approval,
                decision: canonicalDecision,
                timestampMs: nowMs
            )
            guard modeTransitionGeneration == gen else {
                throw MeshProtocolError.modeTransitionFenced
            }
            self.activeKeyProvenance = assertion.provenance
            guard assertion.provenance.isAllowedForRemoteApprovalRelease else {
                throw MeshProtocolError.untrustedBiometricKeyProvenance(assertion.provenance)
            }
            guard !assertion.signatureDerHex.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  !assertion.p256PublicKeyX963Hex.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            else {
                throw MeshProtocolError.missingBiometricSignature("Hardware biometric signature was empty.")
            }

            let signedBundle = try await exec.run {
                try client.decideRemoteApproval(
                    approvalId: approval.approvalId,
                    payloadSha256: approval.payloadSha256,
                    decision: canonicalDecision,
                    biometricModality: assertion.biometricModality,
                    deviceId: deviceId,
                    endpoint: cleanBase,
                    timestampMs: nowMs,
                    biometricChallengeNonce: trimmedNonce,
                    hardwareAssertion: assertion
                )
            }
            guard modeTransitionGeneration == gen else {
                throw MeshProtocolError.modeTransitionFenced
            }

            var wireBody = signedBundle.requestBody
            if wireBody["biometric_challenge_nonce"] == nil {
                wireBody["biometric_challenge_nonce"] = .string(trimmedNonce)
            }
            if let assertionB64 = assertion.appAttestAssertionB64,
               wireBody["app_attest_assertion_b64"] == nil
            {
                wireBody["app_attest_assertion_b64"] = .string(assertionB64)
            }
            if wireBody["biometric_p256_sig_der_hex"] == nil {
                wireBody["biometric_key_algorithm"] = .string(assertion.algorithm)
                wireBody["biometric_p256_pubkey_hex"] = .string(assertion.p256PublicKeyX963Hex)
                wireBody["biometric_p256_spki_hex"] = .string(assertion.p256PublicKeyDerHex)
                wireBody["biometric_p256_sig_der_hex"] = .string(assertion.signatureDerHex)
                wireBody["biometric_p256_sig_raw_hex"] = .string(assertion.signatureRawHex)
                wireBody["key_provenance"] = .string(assertion.provenance.rawValue)
                wireBody["hardware_backed"] = .bool(true)
            }
            let bodyData = try JSONEncoder().encode(wireBody)

            let response = try await net.performMeshRequest(
                url: decideUrl,
                method: "POST",
                body: bodyData,
                purpose: "mesh_decide",
                recordOutcomeOnCompletion: false
            )
            guard modeTransitionGeneration == gen else {
                throw MeshProtocolError.modeTransitionFenced
            }
            guard (200..<300).contains(response.statusCode) else {
                let detail = Self.extractWireErrorDetail(from: response.body)
                await recordFailureNetworkOutcome(
                    NetworkSocketOutcome(
                        purpose: "mesh_decide",
                        url: decideUrl.absoluteString,
                        resolvedIp: response.resolvedIp,
                        method: "POST",
                        statusCode: response.statusCode,
                        txBytes: response.txBytes,
                        estimatedHeaderTxBytes: response.estimatedHeaderTxBytes,
                        measuredBodyTxBytes: response.measuredBodyTxBytes,
                        rxBytes: response.rxBytes,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: false,
                        blockReason: "http_status_\(response.statusCode)",
                        hardLocked: false,
                        tlsPeerCertificateSummary: response.tlsPeerCertificateSummary
                    ),
                    viaNetworkController: true,
                    generation: gen
                )
                if response.statusCode == 409 || response.statusCode == 410 || response.statusCode == 404 {
                    if let _ = await reconcileTerminalApprovalViaSignedPoll(
                        approval: approval,
                        preferHmacTransport: false,
                        triggerLabel: "HTTP \(response.statusCode)"
                    ) {
                        return .failure(
                            MeshProtocolError.httpStatusRejected(
                                response.statusCode,
                                detail: detail.isEmpty ? "reconciled_terminal" : "reconciled_terminal: \(detail)"
                            )
                        )
                    }
                }
                throw MeshProtocolError.httpStatusRejected(response.statusCode, detail: detail)
            }

            let commitNowMs = UInt64(Date().timeIntervalSince1970 * 1000)
            guard let rawResponseBody = String(data: response.body, encoding: .utf8),
                  !rawResponseBody.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            else {
                throw MeshProtocolError.decideAckInvalid(
                    "Decide response body must be non-empty valid UTF-8 JSON."
                )
            }
            // P0 #1, P0 #3, P1 #4 & P1 #5: Require valid Ed25519 `desktopSignatureHex` over locked 13-field
            // `selfware-mesh-decide-ack:v2:...` (strict `toctouMode` + hardware attestation on both `once` and `deny`),
            // `verifyForCommit`, AND hardened native FFI `sw_mobile_record_network_outcome` (`decide_response_json` ->
            // `decide_ack_verified == true`) BEFORE mutating UI approval state!
            let ack = try MeshProtocolVerifier.parseAndVerifyMeshDecisionAck(
                jsonData: response.body,
                expectedDesktopPubkeyHex: pinnedSession.desktopPubkeyHex,
                expectedApprovalId: approval.approvalId,
                expectedDeviceId: deviceId,
                expectedDecision: canonicalDecision,
                expectedPayloadSha256: approval.payloadSha256,
                expectedApprovalExpiresAtMs: approval.expiresAtUnixMs,
                clientNowUnixMs: commitNowMs,
                expectedCreatedAtUnixMs: approval.createdAtUnixMs
            )
            try ack.verifyForCommit(
                expectedApproval: approval,
                requestedDecision: canonicalDecision,
                nowUnixMs: commitNowMs,
                expectedDesktopPubkeyHex: pinnedSession.desktopPubkeyHex,
                deviceId: deviceId
            )
            let verifiedDecideOutcome = NetworkSocketOutcome(
                purpose: "mesh_decide",
                url: decideUrl.absoluteString,
                resolvedIp: response.resolvedIp,
                method: "POST",
                statusCode: response.statusCode,
                txBytes: response.txBytes,
                estimatedHeaderTxBytes: response.estimatedHeaderTxBytes,
                measuredBodyTxBytes: response.measuredBodyTxBytes,
                rxBytes: response.rxBytes,
                txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                blocked: false,
                hardLocked: false,
                deviceId: deviceId,
                desktopPublicKeyHex: ack.desktopPublicKeyHex,
                desktopFingerprintHex: ack.desktopFingerprintHex,
                desktopSignatureHex: ack.desktopSignatureHex,
                tlsPeerCertificateSummary: response.tlsPeerCertificateSummary,
                decideResponseJson: rawResponseBody,
                expectedApprovalId: approval.approvalId,
                expectedDecision: canonicalDecision,
                expectedPayloadSha256: approval.payloadSha256,
                expectedApprovalExpiresAtMs: approval.expiresAtUnixMs,
                clientNowUnixMs: commitNowMs
            )
            _ = try await recordCheckedNetworkOutcome(
                verifiedDecideOutcome,
                viaNetworkController: true,
                generation: gen,
                requirePersistedLedger: true,
                unpersistedError: MeshProtocolError.decideAckInvalid(
                    "Native recordNetworkOutcome unavailable; refusing unverified /decide ack."
                )
            )
            guard modeTransitionGeneration == gen else {
                throw MeshProtocolError.modeTransitionFenced
            }

            if ack.idempotentReplay {
                guard let _ = await reconcileTerminalApprovalViaSignedPoll(
                    approval: approval,
                    preferHmacTransport: false,
                    triggerLabel: "200 idempotent_replay"
                ) else {
                    throw MeshProtocolError.decideAckInvalid(
                        "Idempotent replay ack could not be confirmed evicted by desktop-signed /api/mesh/approvals poll."
                    )
                }
                return .success(ack)
            }

            consumedNonces.insert(approval.serverNonce)
            approvalSubmissionStates[approval.approvalId] = .verifiedAccepted
            pendingApprovals.removeAll { $0.approvalId == approval.approvalId }
            if activeApprovalSheet?.approvalId == approval.approvalId {
                activeApprovalSheet = nil
            }
            lastDecisionError = nil
            lastApprovalErrorBanner = nil

            if canonicalDecision == "once" {
                SelfwareHaptics.milestoneVerified()
                lastDecisionReceipt =
                    "Hardware-attested ONCE committed: \(approval.toolName) (\(approval.approvalId.prefix(8)))"
            } else {
                SelfwareHaptics.milestoneGuardrail()
                lastDecisionReceipt =
                    "Rejected on desktop hub: \(approval.toolName) (\(approval.approvalId.prefix(8)))"
            }
            return .success(ack)
        } catch {
            if case MeshProtocolError.modeTransitionFenced = error {
                if approvalSubmissionStates[approval.approvalId] == .submitting {
                    approvalSubmissionStates[approval.approvalId] = .pending
                }
                return .failure(error)
            }
            failDecisionKeepingPending(approvalId: approval.approvalId, error: error)
            return .failure(error)
        }
    }

    /// Legacy entry point: NEVER commits a live approval on a nonblank string receipt (`P0 #2` & `P0 #3`).
    /// If `signDecision` explicitly fails (`nil`), rejects fail-closed; otherwise delegates strictly
    /// to async transactional `submitApprovalDecision` requiring a cryptographically verified `MeshDecideAckEnvelope`.
    public func recordDecision(
        for approval: MobilePendingApproval,
        decision: String,
        modifyNote: String?,
        signDecision: ((MobilePendingApproval, String) -> String?)? = nil
    ) {
        if isPreviewMode {
            _ = recordPreviewSandboxDecision(for: approval, decision: decision, modifyNote: modifyNote)
            return
        }

        if let signDecision {
            guard let precheck = signDecision(approval, decision),
                  !precheck.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            else {
                failDecisionKeepingPending(
                    approvalId: approval.approvalId,
                    error: MeshProtocolError.missingBiometricSignature(
                        "Signing callback returned nil; live approval kept pending."
                    )
                )
                return
            }
        }

        Task { @MainActor in
            _ = await self.submitApprovalDecision(
                for: approval,
                decision: decision,
                modifyNote: modifyNote
            )
        }
    }

    private func failDecisionKeepingPending(approvalId: String, error: Error) {
        let isHttpRejection: Bool = {
            if case MeshProtocolError.httpStatusRejected = error { return true }
            return false
        }()
        approvalSubmissionStates[approvalId] = isHttpRejection ? .serverRejected : .signingBlocked
        let prefix = isHttpRejection ? "SERVER REJECTED · " : "SIGNING BLOCKED · "
        let banner = error.localizedDescription.hasPrefix("SIGNING BLOCKED")
            || error.localizedDescription.hasPrefix("SERVER REJECTED")
            ? error.localizedDescription
            : "\(prefix)\(error.localizedDescription)"
        lastDecisionReceipt = nil
        lastDecisionError = banner
        lastApprovalErrorBanner = banner
        meshStatusNote = "Decision blocked: \(error.localizedDescription)"
        SelfwareHaptics.milestoneGuardrail()
    }

    private nonisolated static func extractWireErrorDetail(from data: Data) -> String {
        guard !data.isEmpty,
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            return ""
        }
        let code = (obj["error"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let detail = (obj["detail"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if !code.isEmpty && !detail.isEmpty {
            return "\(code) — \(detail)"
        }
        return !detail.isEmpty ? detail : code
    }

    /// Evaluates sovereign LAN URL validity (`P0 #4`): checks lexical private LAN / `.local` / `.lan` / `.ts.net`
    /// rules, and when a `resolver` is supplied, also verifies every resolved DNS address.
    public nonisolated static func isSovereignLanUrl(
        _ url: URL,
        resolver: SovereignLanPinningValidator.HostAddressResolver? = nil
    ) -> Bool {
        if let resolver {
            if case .success = SovereignLanPinningValidator.validateAndResolve(url: url, resolver: resolver) {
                return true
            }
            return false
        }
        if case .success = SovereignLanPinningValidator.validateLexicalUrl(url) {
            return true
        }
        return false
    }

    // MARK: - Preview Sandbox Demo Fixtures

    private static let previewDiffText = """
    @@ -11,3 +11,3 @@
    -    public static let canvas = Color(red: 0.039, green: 0.047, blue: 0.055) // #0a0c0e
    -    public static let textMuted = Color(red: 0.431, green: 0.498, blue: 0.569) // 3.85:1
    +    public static let canvas = Color(red: 0.051, green: 0.067, blue: 0.090) // #0D1117
    +    public static let textMuted = Color(red: 0.545, green: 0.596, blue: 0.659) // 4.8:1 AA
    """

    public static let previewApprovalCard = MobilePendingApproval(
        approvalId: "appr_preview_01",
        toolName: "file_edit",
        riskLabel: "[writes workspace]",
        summary: "Tighten WCAG contrast tokens & 44pt touch targets in SelfwareTheme.swift",
        diffOrPreview: previewDiffText,
        payloadSha256: MobilePendingApproval.computeCanonicalPayloadSha256(
            toolName: "file_edit",
            diffOrPreview: previewDiffText
        ),
        biometricChallengeNonce: "preview_demo_nonce_01",
        isLocalPreview: true
    )

    public static let previewPdvrCards: [PdvrTraceCardModel] = [
        PdvrTraceCardModel(
            id: "pdvr-1",
            stepLabel: "Demo 1",
            title: "[PREVIEW] Audit mobile contrast & touch ergonomics",
            role: .architect,
            state: .partial,
            filePath: "mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/SelfwareTheme.swift",
            durationMs: 420,
            tokensUsed: 1840,
            plan: "Demo fixture: verify text/surface pairs hit WCAG AA >= 4.5:1 and enforce 44pt minimums.",
            action: "Demo fixture: elevated #0D1117/#161B22/#1C232D and #8B98A8.",
            verify: "Demo sandbox fixture (not a live run).",
            reflect: "Preview Mode isolates demo data from live telemetry."
        ),
        PdvrTraceCardModel(
            id: "pdvr-2",
            stepLabel: "Demo 2",
            title: "[PREVIEW] Stage single-column approval sheet",
            role: .coder,
            state: .approval,
            filePath: "mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/ControlPlaneView.swift",
            durationMs: 680,
            tokensUsed: 3120,
            plan: "Demo fixture: stage bottom sheet with stacked red/green diff and thumb-zone actions.",
            action: "Awaiting human preview interaction.",
            verify: "Pending human preview decision (sandbox).",
            reflect: "Horizontal scroll locked strictly to diff code block."
        ),
        PdvrTraceCardModel(
            id: "pdvr-3",
            stepLabel: "Demo 3",
            title: "[PREVIEW] Validate Air-Gap quiescence & fenced widget actions",
            role: .tester,
            state: .running,
            filePath: "mobile/ios/SelfwareSubstrate/Tests/SelfwareSubstrateUITests/ControlPlaneP0P1SecurityTests.swift",
            durationMs: 910,
            tokensUsed: 1290,
            plan: "Run P0/P1 SwiftPM XCTest suite against Air-Gap cancellation, DNS rebinding, and state fencing.",
            action: "Executing SwiftPM security & visual conformance suite.",
            verify: "Zero cloud egress observed; fail-closed telemetry schema verified.",
            reflect: "Keep all existing accessibility identifiers stable."
        ),
        PdvrTraceCardModel(
            id: "pdvr-4",
            stepLabel: "Demo 4",
            title: "[PREVIEW] Sweep iPad hero centering & idiom-aware RAM tiers",
            role: .reviewer,
            state: .partial,
            filePath: "mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/ModelManagerView.swift",
            durationMs: 310,
            tokensUsed: 940,
            plan: "Apply AGENTS.md Rule 5 across Control Plane, Hero banner, and Models & Nodes.",
            action: "Centered hero card on 992pt iPad canvas, page-sized modal sheets, and iPad RAM labels.",
            verify: "Zero literal 'iPhone' strings on iPad; sheets open at full readable page width.",
            reflect: "Single-column flow keeps primary actions comfortably in thumb reach."
        ),
    ]

    public static let previewCheckpoints: [FrostCheckpointEntry] = [
        FrostCheckpointEntry(id: "ckpt-preview-b", label: "[PREVIEW] Pre-diff clean tree", timestamp: "demo", state: .partial),
        FrostCheckpointEntry(id: "ckpt-preview-a", label: "[PREVIEW] Theme & WCAG pass", timestamp: "demo", state: .partial),
    ]
}

// MARK: - Control Plane Screen

public struct ControlPlaneView: View {
    @ObservedObject public var store: ControlPlaneStore
    public let airGapHardLock: Bool
    public let isEmbeddedInSheet: Bool
    public let onSubmitApprovalDecision: ((MobilePendingApproval, String, String?) async -> Result<MeshDecideAckEnvelope, Error>)?

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @State private var expandedCardIds: Set<String> = ["pdvr-2"]
    @State private var showFrostTimeline: Bool = false
    @State private var showRecentNodesHistory: Bool = false

    public init(
        store: ControlPlaneStore,
        airGapHardLock: Bool,
        isEmbeddedInSheet: Bool = false,
        onSubmitApprovalDecision: ((MobilePendingApproval, String, String?) async -> Result<MeshDecideAckEnvelope, Error>)? = nil
    ) {
        self.store = store
        self.airGapHardLock = airGapHardLock
        self.isEmbeddedInSheet = isEmbeddedInSheet
        self.onSubmitApprovalDecision = onSubmitApprovalDecision
    }

    public var body: some View {
        Group {
            if isEmbeddedInSheet {
                scrollContent
            } else {
                scrollContent
                    .navigationTitle("Control Plane")
            }
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .sheet(item: $store.activeApprovalSheet) { approval in
            let subState = store.submissionState(for: approval.approvalId)
            ApprovalDiffBottomSheet(
                approval: approval,
                isPreviewMode: store.isPreviewMode || approval.isLocalPreview,
                isSubmitting: store.isSubmittingDecision || subState == .submitting,
                submissionState: subState,
                isAirGapHardLocked: airGapHardLock || store.isAirGapHardLocked,
                hasVerifiedQrPinnedSession: store.hasVerifiedQrPinnedSession,
                keyProvenance: store.activeKeyProvenance,
                isSigningBlocked: subState == .signingBlocked,
                errorMessage: approval.isLocalPreview ? nil : store.displayedDecisionError,
                onDecide: { decision, note in
                    if store.isPreviewMode || approval.isLocalPreview {
                        _ = store.recordPreviewSandboxDecision(
                            for: approval,
                            decision: decision,
                            modifyNote: note
                        )
                    } else if let onSubmitApprovalDecision {
                        Task { @MainActor in
                            _ = await onSubmitApprovalDecision(approval, decision, note)
                        }
                    } else {
                        Task { @MainActor in
                            _ = await store.submitApprovalDecision(
                                for: approval,
                                decision: decision,
                                modifyNote: note
                            )
                        }
                    }
                }
            )
            .selfwareResponsiveSheetPresentation(horizontalSizeClass: horizontalSizeClass)
        }
    }

    private var scrollContent: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: SelfwareMetrics.sectionSpacing) {
                previewModeControlBanner
                executionHeaderCard
                pairedDesktopNodeSwitcherCard
                contextBudgetGaugeCard
                pendingApprovalsSection
                if store.showsSegregatedPreviewSandboxSection && !store.isPreviewMode {
                    previewSandboxSection
                }
                swarmRoleTabsBar
                pdvrFeedSection
                frostRecoverySection
            }
            .selfwareCenteredColumn(maxWidth: SelfwareMetrics.wideContentMaxWidth)
            .padding(SelfwareMetrics.screenPadding)
            .padding(.bottom, 24)
        }
    }

    // MARK: - Explicit All-Screen Preview Mode Toggle & Unmistakable Sandbox Banner (P1 #8)

    private var previewModeControlBanner: some View {
        VStack(alignment: .leading, spacing: 10) {
            Toggle(
                isOn: Binding(
                    get: { store.isPreviewMode },
                    set: { enabled in
                        SelfwareHaptics.selection()
                        store.setPreviewMode(enabled)
                    }
                )
            ) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("Preview Sandbox Mode")
                        .font(SelfwareTypography.cardTitle)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("Inspect UI fixtures without calling FFI or altering live Privacy Ledger counters.")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
            }
            .frame(minHeight: SelfwareMetrics.minTouchTarget)
            .tint(SelfwarePalette.stateApproval)
            .accessibilityIdentifier("sw.control.previewModeToggle")

            if store.isPreviewMode {
                HStack(alignment: .top, spacing: 10) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .foregroundStyle(SelfwarePalette.stateApproval)
                    VStack(alignment: .leading, spacing: 4) {
                        Text("PREVIEW SANDBOX — DEMO DATA ONLY")
                            .font(SelfwareTypography.monoBadge)
                            .foregroundStyle(SelfwarePalette.stateApproval)
                        Text("All gauges, approval cards, and PDVR steps below are isolated demo fixtures. Decisions stay local and never release remote desktop gates.")
                            .font(SelfwareTypography.bodySecondary)
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .padding(12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.stateApproval.opacity(0.14))
                .overlay(
                    RoundedRectangle(cornerRadius: 10)
                        .strokeBorder(SelfwarePalette.stateApproval.opacity(0.75), lineWidth: 1.2)
                )
                .clipShape(RoundedRectangle(cornerRadius: 10))
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("sw.control.previewBanner")
            }
        }
        .selfwareCard(
            background: store.isPreviewMode ? SelfwarePalette.panelAlt : SelfwarePalette.panel,
            borderColor: store.isPreviewMode ? SelfwarePalette.stateApproval : SelfwarePalette.hairline,
            lineWidth: store.isPreviewMode ? 1.4 : 1.0
        )
    }

    // MARK: - Execution Mode Switcher & Honest Production Kill Switch

    private var executionHeaderCard: some View {
        let isPausedDisplay = store.isPreviewMode ? store.previewIsRunPaused : store.isRunPaused
        return VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 8) {
                Menu {
                    ForEach(ExecutionMode.allCases) { mode in
                        Button {
                            SelfwareHaptics.selection()
                            store.executionMode = mode
                        } label: {
                            Label(
                                "\(mode.rawValue) — \(mode.riskSummary)",
                                systemImage: mode == store.executionMode ? "checkmark.circle.fill" : "circle"
                            )
                        }
                    }
                } label: {
                    HStack(spacing: 8) {
                        Circle()
                            .fill(store.executionMode.color)
                            .frame(width: 9, height: 9)
                        Text(store.executionMode.rawValue)
                            .font(SelfwareTypography.monoBadge)
                            .foregroundStyle(store.executionMode.color)
                        Image(systemName: "chevron.down")
                            .font(.caption.weight(.bold))
                            .foregroundStyle(store.executionMode.color)
                    }
                    .padding(.horizontal, 14)
                    .frame(minHeight: SelfwareMetrics.minTouchTarget)
                    .background(store.executionMode.color.opacity(0.14))
                    .overlay(
                        Capsule()
                            .strokeBorder(store.executionMode.color.opacity(0.55), lineWidth: 1.2)
                    )
                    .clipShape(Capsule())
                }
                .accessibilityIdentifier("sw.control.executionModePill")

                Spacer(minLength: 4)

                if store.isPreviewMode {
                    HonestStatusBadge("PREVIEW SANDBOX", level: .partial)
                } else {
                    let effectiveHardLock = airGapHardLock || store.isAirGapHardLocked
                    let activeLanPaired = !effectiveHardLock && store.hasMutualHmacPairedSession
                    let badgeText: String = {
                        if activeLanPaired {
                            return "LAN PAIRED · PINNED"
                        }
                        if effectiveHardLock {
                            return "AIR-GAP LOCKED"
                        }
                        if store.hasVerifiedQrPinnedSession {
                            return "QR-PINNED · NO HMAC KEY"
                        }
                        return "UNPAIRED"
                    }()
                    HonestStatusBadge(
                        badgeText,
                        level: activeLanPaired ? .verified : .partial
                    )
                }
            }

            Text(store.executionMode.riskSummary)
                .font(SelfwareTypography.bodySecondary)
                .foregroundStyle(SelfwarePalette.textSecondary)

            HStack(spacing: 10) {
                Button {
                    store.togglePauseKillSwitch()
                } label: {
                    let buttonTitle: String = {
                        if store.isPreviewMode {
                            return isPausedDisplay ? "Resume Demo" : "Pause Demo"
                        }
                        return store.canAbortActiveOperation ? "Pause / Abort" : "No Active Operation"
                    }()
                    let buttonIcon: String = {
                        if store.isPreviewMode && isPausedDisplay {
                            return "play.fill"
                        }
                        return "stop.circle.fill"
                    }()
                    Label(buttonTitle, systemImage: buttonIcon)
                        .font(SelfwareTypography.body.weight(.semibold))
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                }
                .buttonStyle(.borderedProminent)
                .tint(
                    store.isPreviewMode
                        ? (isPausedDisplay ? SelfwarePalette.stateVerified : SelfwarePalette.stateApproval)
                        : (store.canAbortActiveOperation ? SelfwarePalette.stateGuardrail : SelfwarePalette.panelAlt)
                )
                .disabled(!store.isPreviewMode && !store.canAbortActiveOperation)
                .accessibilityIdentifier("sw.control.killSwitchButton")

                Button {
                    SelfwareHaptics.tap()
                    store.refreshFromDesktopMesh(airGapHardLock: airGapHardLock)
                } label: {
                    Image(systemName: "arrow.clockwise")
                        .font(.body.weight(.semibold))
                        .higTouchTarget()
                }
                .buttonStyle(.bordered)
                .tint(SelfwarePalette.textPrimary)
                .accessibilityLabel("Sync desktop approvals")
                .accessibilityIdentifier("sw.control.syncButton")
            }

            if let err = store.displayedDecisionError {
                Text(err)
                    .font(SelfwareTypography.monoCode.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.stateGuardrail)
                    .accessibilityIdentifier("sw.control.guardrailError")
            }
            if let note = store.displayedStatusNote {
                Text(note)
                    .font(SelfwareTypography.monoCode)
                    .foregroundStyle(SelfwarePalette.textMuted)
            }
            if let receipt = store.displayedDecisionReceipt {
                Text(receipt)
                    .font(SelfwareTypography.monoCode)
                    .foregroundStyle(store.isPreviewMode ? SelfwarePalette.stateApproval : SelfwarePalette.stateVerified)
                    .accessibilityIdentifier("sw.control.decisionReceipt")
            }
        }
        .selfwareCard()
    }

    // MARK: - Paired Desktop Node Switcher & Secret-Free Recent History (`P1-2`)

    private var pairedDesktopNodeSwitcherCard: some View {
        let nodes = store.recentPairedNodes
        let effectiveHardLock = airGapHardLock || store.isAirGapHardLocked
        let statusLabel: String = {
            if store.isPreviewMode {
                return "PREVIEW SANDBOX"
            }
            if store.hasVerifiedQrPinnedSession {
                return "QR-PINNED · ACTIVE"
            }
            if effectiveHardLock {
                return "AIR-GAP LOCKED"
            }
            return nodes.isEmpty ? "NO NODE PAIRED" : "RE-VERIFY REQUIRED"
        }()
        let statusLevel: HonestStatusBadge.Level = {
            if !store.isPreviewMode && store.hasVerifiedQrPinnedSession && !effectiveHardLock {
                return .verified
            }
            return .partial
        }()

        return VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Text("PAIRED DESKTOP NODES")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer(minLength: 4)
                HonestStatusBadge(statusLabel, level: statusLevel)
                    .accessibilityIdentifier("sw.control.nodeSwitcher.statusBadge")
            }

            if nodes.isEmpty {
                Text("No recent QR-pinned desktop nodes recorded. Pair a workstation or laptop via QR in Models & Nodes.")
                    .font(SelfwareTypography.bodySecondary)
                    .foregroundStyle(SelfwarePalette.textSecondary)
            } else {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(nodes) { node in
                            let isSelected = store.isActivePairedNode(node)
                            let isVerifiedActive = isSelected && store.hasVerifiedQrPinnedSession && !effectiveHardLock
                            Button {
                                SelfwareHaptics.selection()
                                _ = store.switchActivePairedNode(node)
                            } label: {
                                HStack(spacing: 6) {
                                    Circle()
                                        .fill(
                                            isVerifiedActive
                                                ? SelfwarePalette.stateVerified
                                                : (isSelected ? SelfwarePalette.stateApproval : SelfwarePalette.textMuted)
                                        )
                                        .frame(width: 8, height: 8)
                                    Text(node.displayName)
                                        .font(SelfwareTypography.monoBadge)
                                    Text("· \(node.shortFingerprint)")
                                        .font(SelfwareTypography.monoCode)
                                        .foregroundStyle(isSelected ? SelfwarePalette.textPrimary : SelfwarePalette.textMuted)
                                }
                                .padding(.horizontal, 12)
                                .frame(minHeight: SelfwareMetrics.minTouchTarget)
                                .foregroundStyle(SelfwarePalette.textPrimary)
                                .background(isSelected ? SelfwarePalette.panelAlt : SelfwarePalette.panel)
                                .overlay(
                                    Capsule()
                                        .strokeBorder(
                                            isVerifiedActive
                                                ? SelfwarePalette.stateVerified.opacity(0.75)
                                                : (isSelected ? SelfwarePalette.chromeAccent : SelfwarePalette.hairline),
                                            lineWidth: isSelected ? 1.3 : 1.0
                                        )
                                )
                                .clipShape(Capsule())
                            }
                            .buttonStyle(.plain)
                            .disabled(store.isPreviewMode)
                            .accessibilityLabel("\(node.displayName), fingerprint \(node.shortFingerprint)")
                            .accessibilityHint(
                                isSelected
                                    ? "Currently selected QR-pinned desktop node."
                                    : "Switches active QR-pinned desktop target to \(node.displayName)."
                            )
                            .accessibilityIdentifier("sw.control.nodeSwitcher.pill.\(node.id)")
                        }
                    }
                }

                Button {
                    SelfwareHaptics.tap()
                    withAnimation(.easeOut(duration: SelfwareMetrics.fastTransitionSeconds)) {
                        showRecentNodesHistory.toggle()
                    }
                } label: {
                    HStack(spacing: 6) {
                        Text("Recent Node History (\(nodes.count))")
                            .font(SelfwareTypography.monoCode)
                            .foregroundStyle(SelfwarePalette.textSecondary)
                        Spacer()
                        Image(systemName: showRecentNodesHistory ? "chevron.up" : "chevron.down")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(SelfwarePalette.textMuted)
                    }
                    .frame(minHeight: SelfwareMetrics.minTouchTarget)
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("sw.control.nodeSwitcher.historyToggle")

                if showRecentNodesHistory {
                    VStack(alignment: .leading, spacing: 8) {
                        ForEach(nodes) { node in
                            let isSelected = store.isActivePairedNode(node)
                            HStack(spacing: 10) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(node.displayName)
                                        .font(SelfwareTypography.bodySecondary.weight(.semibold))
                                        .foregroundStyle(SelfwarePalette.textPrimary)
                                    Text("\(node.endpoint) · fp \(node.shortFingerprint)")
                                        .font(SelfwareTypography.monoCode)
                                        .foregroundStyle(SelfwarePalette.textMuted)
                                        .lineLimit(1)
                                }
                                Spacer(minLength: 4)
                                if !isSelected {
                                    Button("Switch") {
                                        SelfwareHaptics.selection()
                                        _ = store.switchActivePairedNode(node)
                                    }
                                    .font(SelfwareTypography.monoBadge)
                                    .buttonStyle(.bordered)
                                    .tint(SelfwarePalette.chromeAccentInk)
                                    .disabled(store.isPreviewMode)
                                    .frame(minHeight: SelfwareMetrics.minTouchTarget)
                                } else {
                                    HonestStatusBadge(
                                        store.hasVerifiedQrPinnedSession ? "ACTIVE" : "SELECTED",
                                        level: store.hasVerifiedQrPinnedSession ? .verified : .partial
                                    )
                                }
                                Button {
                                    SelfwareHaptics.tap()
                                    store.removeRecentPairedNode(id: node.id)
                                } label: {
                                    Image(systemName: "xmark.circle.fill")
                                        .foregroundStyle(SelfwarePalette.textMuted)
                                        .higTouchTarget()
                                }
                                .buttonStyle(.plain)
                                .accessibilityLabel("Remove \(node.displayName) from recent nodes")
                            }
                            .selfwareCard(background: SelfwarePalette.panelAlt, padding: 10)
                        }
                    }
                    .accessibilityIdentifier("sw.control.nodeSwitcher.historyList")
                }
            }
        }
        .selfwareCard()
        .accessibilityIdentifier("sw.control.nodeSwitcher")
    }

    // MARK: - Honest Measured Context & Budget Gauge (`UNMEASURED` When Nil)

    private var contextBudgetGaugeCard: some View {
        let ctxFrac = store.contextFraction
        let bgtFrac = store.displayedBudgetFraction
        let badgeLabel: String = {
            if store.isPreviewMode { return "PREVIEW FIXTURE" }
            if ctxFrac == nil && bgtFrac == nil { return "UNMEASURED" }
            return store.isPartialBudgetAlert ? "PARTIAL · NEAR CAP" : "MEASURED"
        }()
        let badgeLevel: HonestStatusBadge.Level = {
            if store.isPreviewMode || (ctxFrac == nil && bgtFrac == nil) || store.isPartialBudgetAlert {
                return .partial
            }
            return .info
        }()

        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("CONTEXT & BUDGET")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge(badgeLabel, level: badgeLevel)
                    .accessibilityIdentifier("sw.control.budgetStatusBadge")
            }

            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Context Window")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    Spacer()
                    Text(store.displayedContextSummary)
                        .font(SelfwareTypography.monoCode.weight(.semibold))
                        .monospacedDigit()
                        .foregroundStyle(ctxFrac == nil ? SelfwarePalette.stateApproval : SelfwarePalette.textPrimary)
                        .accessibilityIdentifier("sw.control.contextReadout")
                }
                if let ctxFrac {
                    ProgressView(value: ctxFrac)
                        .tint(store.isPartialBudgetAlert ? SelfwarePalette.stateApproval : SelfwarePalette.stateRunning)
                }
            }

            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Compute Budget")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    Spacer()
                    Text(store.displayedBudgetSummary)
                        .font(SelfwareTypography.monoCode.weight(.semibold))
                        .monospacedDigit()
                        .foregroundStyle(bgtFrac == nil ? SelfwarePalette.stateApproval : SelfwarePalette.textPrimary)
                        .accessibilityIdentifier("sw.control.budgetReadout")
                }
                if let bgtFrac {
                    ProgressView(value: bgtFrac)
                        .tint(SelfwarePalette.chromeAccent)
                }
            }
        }
        .selfwareCard()
    }

    // MARK: - Pending Approval Gates

    private var pendingApprovalsSection: some View {
        let approvals = store.displayedApprovals
        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("PERMISSION GATES")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(approvals.isEmpty ? SelfwarePalette.textMuted : SelfwarePalette.stateApproval)
                Spacer()
                HonestStatusBadge(
                    approvals.isEmpty ? "0 PENDING" : "\(approvals.count) PENDING",
                    level: approvals.isEmpty ? .info : .partial
                )
            }

            if approvals.isEmpty {
                Text(
                    store.isPairedOverLan
                        ? "No pending desktop permission gates. Tap sync to poll signed /api/mesh/approvals."
                        : "No pending live permission gates."
                )
                .font(SelfwareTypography.bodySecondary)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .selfwareCard(background: SelfwarePalette.panel, padding: 14)
            } else {
                ForEach(approvals) { approval in
                    let subState = store.submissionState(for: approval.approvalId)
                    let cardCta = store.evaluateApproveCtaState(for: approval, airGapHardLock: airGapHardLock)
                    Button {
                        SelfwareHaptics.milestoneApproval()
                        store.activeApprovalSheet = approval
                    } label: {
                        VStack(alignment: .leading, spacing: 8) {
                            HStack {
                                Text(approval.toolName)
                                    .font(SelfwareTypography.monoBadge)
                                    .foregroundStyle(SelfwarePalette.stateApproval)
                                Text(approval.riskLabel)
                                    .font(SelfwareTypography.monoCode)
                                    .foregroundStyle(SelfwarePalette.textMuted)
                                Spacer()
                                if store.isPreviewMode || approval.isLocalPreview {
                                    HonestStatusBadge("PREVIEW", level: .partial)
                                } else if cardCta.blockReason == .airGapHardLocked {
                                    HonestStatusBadge("AIR-GAP LOCKED", level: .blocked)
                                } else if cardCta.isBlocked || subState == .signingBlocked {
                                    HonestStatusBadge("SIGNING BLOCKED", level: .blocked)
                                } else {
                                    HonestStatusBadge(
                                        subState.rawValue,
                                        level: subState == .serverRejected ? .blocked : .partial
                                    )
                                }
                            }
                            Text(approval.summary)
                                .font(SelfwareTypography.body.weight(.medium))
                                .foregroundStyle(SelfwarePalette.textPrimary)
                                .multilineTextAlignment(.leading)
                            HStack {
                                Text(
                                    store.isPreviewMode || approval.isLocalPreview
                                        ? "Review diff & decide"
                                        : (cardCta.isBlocked ? "Inspect diff · \(cardCta.label)" : "Hardware-sign & submit decision")
                                )
                                .font(SelfwareTypography.monoBadge)
                                .foregroundStyle(cardCta.isBlocked ? SelfwarePalette.textMuted : SelfwarePalette.chromeAccentInk)
                                Spacer()
                                Image(
                                    systemName: store.isPreviewMode || approval.isLocalPreview
                                        ? "chevron.up.circle.fill"
                                        : (cardCta.isBlocked ? "lock.slash.fill" : "lock.shield.fill")
                                )
                                .foregroundStyle(cardCta.isBlocked ? SelfwarePalette.textMuted : SelfwarePalette.chromeAccentInk)
                            }
                        }
                        .selfwareCard(
                            background: SelfwarePalette.panelAlt,
                            borderColor: SelfwarePalette.stateApproval.opacity(0.6)
                        )
                    }
                    .buttonStyle(.plain)
                    .accessibilityHint(cardCta.accessibilityHint)
                    .accessibilityIdentifier("sw.control.approvalCard.\(approval.approvalId)")
                }
            }
        }
    }

    // MARK: - Segregated Preview Demo Sandbox (`P0 #3`)

    @ViewBuilder
    private var previewSandboxSection: some View {
        if !store.previewApprovals.isEmpty || store.lastPreviewSandboxReceipt != nil {
            VStack(alignment: .leading, spacing: 10) {
                HStack {
                    Text("LOCAL PREVIEW SANDBOX (NO REMOTE MUTATION)")
                        .font(SelfwareTypography.sectionLabel)
                        .foregroundStyle(SelfwarePalette.textMuted)
                    Spacer()
                    HonestStatusBadge("PREVIEW ONLY", level: .info)
                }
                .accessibilityIdentifier("sw.control.previewSandboxBanner")

                ForEach(store.previewApprovals) { approval in
                    Button {
                        SelfwareHaptics.selection()
                        store.activeApprovalSheet = approval
                    } label: {
                        VStack(alignment: .leading, spacing: 8) {
                            HStack {
                                Text(approval.toolName)
                                    .font(SelfwareTypography.monoBadge)
                                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                                Text(approval.riskLabel)
                                    .font(SelfwareTypography.monoCode)
                                    .foregroundStyle(SelfwarePalette.textMuted)
                                Spacer()
                                HonestStatusBadge("[PREVIEW ONLY]", level: .info)
                            }
                            Text(approval.summary)
                                .font(SelfwareTypography.body.weight(.medium))
                                .foregroundStyle(SelfwarePalette.textPrimary)
                                .multilineTextAlignment(.leading)
                            HStack {
                                Text("Inspect unified diff demo")
                                    .font(SelfwareTypography.monoBadge)
                                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                                Spacer()
                                Image(systemName: "chevron.up.circle.fill")
                                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                            }
                        }
                        .selfwareCard(
                            background: SelfwarePalette.panelAlt,
                            borderColor: SelfwarePalette.hairline
                        )
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("sw.control.previewCard.\(approval.approvalId)")
                }

                if let sandboxReceipt = store.lastPreviewSandboxReceipt {
                    Text(sandboxReceipt)
                        .font(SelfwareTypography.monoCode)
                        .foregroundStyle(SelfwarePalette.textMuted)
                        .accessibilityIdentifier("sw.control.previewSandboxReceipt")
                }
            }
        }
    }

    // MARK: - Swarm Role Segmented Tabs

    private var swarmRoleTabsBar: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("SWARM WORKERS")
                .font(SelfwareTypography.sectionLabel)
                .foregroundStyle(SelfwarePalette.textMuted)

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    ForEach(SwarmWorkerRole.allCases) { role in
                        let isSelected = store.selectedRole == role
                        Button {
                            SelfwareHaptics.selection()
                            withAnimation(
                                reduceMotion
                                    ? .easeInOut(duration: SelfwareMetrics.fastTransitionSeconds)
                                    : .easeOut(duration: SelfwareMetrics.standardTransitionSeconds)
                            ) {
                                store.selectedRole = role
                            }
                        } label: {
                            Text(role.rawValue)
                                .font(SelfwareTypography.monoBadge)
                                .padding(.horizontal, 14)
                                .frame(minHeight: SelfwareMetrics.minTouchTarget)
                                .foregroundStyle(isSelected ? Color.white : SelfwarePalette.textPrimary)
                                .background(isSelected ? SelfwarePalette.chromeAccentInk : SelfwarePalette.panelAlt)
                                .overlay(
                                    Capsule()
                                        .strokeBorder(isSelected ? Color.clear : SelfwarePalette.hairline, lineWidth: 1)
                                )
                                .clipShape(Capsule())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("sw.control.roleTab.\(role.rawValue.lowercased())")
                    }
                }
            }
        }
    }

    // MARK: - Collapsible PDVR Trace Feed

    private var pdvrFeedSection: some View {
        let cards = store.filteredCards
        return VStack(alignment: .leading, spacing: 10) {
            Text("PDVR TRACE")
                .font(SelfwareTypography.sectionLabel)
                .foregroundStyle(SelfwarePalette.textMuted)

            if cards.isEmpty {
                Text("No live PDVR trace steps recorded for this session.")
                    .font(SelfwareTypography.bodySecondary)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .selfwareCard(background: SelfwarePalette.panel, padding: 14)
            } else {
                ForEach(cards) { card in
                    let isExpanded = expandedCardIds.contains(card.id)
                    VStack(alignment: .leading, spacing: 10) {
                        Button {
                            SelfwareHaptics.tap()
                            withAnimation(.easeOut(duration: SelfwareMetrics.fastTransitionSeconds)) {
                                if isExpanded {
                                    expandedCardIds.remove(card.id)
                                } else {
                                    expandedCardIds.insert(card.id)
                                }
                            }
                        } label: {
                            HStack(alignment: .top, spacing: 10) {
                                Circle()
                                    .fill(card.state.color)
                                    .frame(width: 10, height: 10)
                                    .padding(.top, 6)
                                VStack(alignment: .leading, spacing: 4) {
                                    HStack(spacing: 6) {
                                        Text("\(card.stepLabel) · \(card.role.rawValue)")
                                            .font(SelfwareTypography.monoCode)
                                            .foregroundStyle(SelfwarePalette.textMuted)
                                        Spacer()
                                        HonestStatusBadge(card.state.rawValue, level: card.state.badgeLevel)
                                    }
                                    Text(card.title)
                                        .font(SelfwareTypography.body.weight(.semibold))
                                        .foregroundStyle(SelfwarePalette.textPrimary)
                                        .multilineTextAlignment(.leading)
                                    Text("\(card.durationMs)ms · \(card.tokensUsed) tok")
                                        .font(SelfwareTypography.monoCode)
                                        .monospacedDigit()
                                        .foregroundStyle(SelfwarePalette.textSecondary)
                                }
                                Image(systemName: isExpanded ? "chevron.up" : "chevron.down")
                                    .font(.footnote.weight(.semibold))
                                    .foregroundStyle(SelfwarePalette.textMuted)
                                    .padding(.top, 4)
                            }
                            .frame(minHeight: SelfwareMetrics.minTouchTarget, alignment: .leading)
                        }
                        .buttonStyle(.plain)

                        if isExpanded {
                            Divider().background(SelfwarePalette.hairline)
                            Text(card.filePath)
                                .font(SelfwareTypography.monoCode)
                                .foregroundStyle(SelfwarePalette.chromeAccentInk)
                                .lineLimit(2)
                            pdvrRow("PLAN", card.plan)
                            pdvrRow("DO", card.action)
                            pdvrRow("VERIFY", card.verify)
                            pdvrRow("REFLECT", card.reflect)
                        }
                    }
                    .selfwareCard()
                    .accessibilityIdentifier("sw.control.pdvr.\(card.id)")
                }
            }
        }
    }

    private func pdvrRow(_ phase: String, _ text: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(phase)
                .font(SelfwareTypography.sectionLabel)
                .foregroundStyle(SelfwarePalette.textMuted)
            Text(text)
                .font(SelfwareTypography.bodySecondary)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    // MARK: - Frost Recovery Checkpoints (Real Vault Rollback in Production)

    private var frostRecoverySection: some View {
        let checkpoints = store.displayedCheckpoints
        return VStack(alignment: .leading, spacing: 10) {
            Button {
                SelfwareHaptics.tap()
                withAnimation(.easeOut(duration: SelfwareMetrics.fastTransitionSeconds)) {
                    showFrostTimeline.toggle()
                }
            } label: {
                HStack {
                    Text("FROST RECOVERY (VAULT SNAPSHOTS)")
                        .font(SelfwareTypography.sectionLabel)
                        .foregroundStyle(SelfwarePalette.textMuted)
                    Spacer()
                    Text("\(checkpoints.count)")
                        .font(SelfwareTypography.monoCode)
                        .foregroundStyle(SelfwarePalette.textMuted)
                    Image(systemName: showFrostTimeline ? "chevron.up" : "chevron.down")
                        .foregroundStyle(SelfwarePalette.textMuted)
                }
                .frame(minHeight: SelfwareMetrics.minTouchTarget)
            }
            .buttonStyle(.plain)

            if showFrostTimeline {
                if checkpoints.isEmpty {
                    Text("No earlier encrypted micro-app vault snapshots available yet.")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                } else {
                    ForEach(checkpoints) { ckpt in
                        HStack(spacing: 10) {
                            VStack(alignment: .leading, spacing: 3) {
                                Text(ckpt.label)
                                    .font(SelfwareTypography.body.weight(.medium))
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                                Text("\(ckpt.id) · \(ckpt.timestamp)")
                                    .font(SelfwareTypography.monoCode)
                                    .foregroundStyle(SelfwarePalette.textMuted)
                            }
                            Spacer()
                            Button {
                                store.resumeCheckpoint(ckpt)
                            } label: {
                                Text("Resume")
                                    .font(SelfwareTypography.monoBadge)
                                    .padding(.horizontal, 12)
                                    .frame(minHeight: SelfwareMetrics.minTouchTarget)
                            }
                            .buttonStyle(.bordered)
                            .tint(SelfwarePalette.chromeAccentInk)
                        }
                        .selfwareCard(background: SelfwarePalette.panelAlt, padding: 12)
                    }
                }
            }
        }
        .selfwareCard()
    }
}

// MARK: - Responsive Approval & Single-Column Unified Diff Sheet (`P0 #3` + Real-iPad `Finding B`)

public struct ApprovalDiffBottomSheet: View {
    public let approval: MobilePendingApproval
    public let isPreviewMode: Bool
    public let isSubmitting: Bool
    public let submissionState: ApprovalSubmissionState
    public let isAirGapHardLocked: Bool
    public let hasVerifiedQrPinnedSession: Bool
    public let keyProvenance: KeyOriginProvenance?
    public let isSigningBlocked: Bool
    public let errorMessage: String?
    public let onDecide: (_ decision: String, _ modifyNote: String?) -> Void

    @State private var showModifyField: Bool = false
    @State private var modifyNote: String = ""

    public init(
        approval: MobilePendingApproval,
        isPreviewMode: Bool = false,
        isSubmitting: Bool = false,
        submissionState: ApprovalSubmissionState = .pending,
        isAirGapHardLocked: Bool = false,
        hasVerifiedQrPinnedSession: Bool = true,
        keyProvenance: KeyOriginProvenance? = nil,
        isSigningBlocked: Bool = false,
        errorMessage: String? = nil,
        errorBanner: String? = nil,
        onDecide: @escaping (_ decision: String, _ modifyNote: String?) -> Void
    ) {
        self.approval = approval
        self.isPreviewMode = isPreviewMode || approval.isLocalPreview
        self.isSubmitting = isSubmitting || submissionState == .submitting
        self.submissionState = submissionState
        self.isAirGapHardLocked = isAirGapHardLocked
        self.hasVerifiedQrPinnedSession = hasVerifiedQrPinnedSession
        self.keyProvenance = keyProvenance
        self.isSigningBlocked = isSigningBlocked || submissionState == .signingBlocked
        self.errorMessage = errorMessage ?? errorBanner
        self.onDecide = onDecide
    }

    public var approveCtaState: ApprovalCtaState {
        Self.resolveApproveCtaState(
            approval: approval,
            isPreviewMode: isPreviewMode,
            isSubmitting: isSubmitting,
            submissionState: submissionState,
            isAirGapHardLocked: isAirGapHardLocked,
            hasVerifiedQrPinnedSession: hasVerifiedQrPinnedSession,
            keyProvenance: keyProvenance,
            isSigningBlocked: isSigningBlocked,
            errorMessage: errorMessage
        )
    }

    public nonisolated static func hasStructurallyValidLiveChallenge(_ approval: MobilePendingApproval) -> Bool {
        guard MeshHexCodec.isValidLowerOrUpperHex(approval.payloadSha256, byteCount: 32) else {
            return false
        }
        let cleanBioNonce = approval.biometricChallengeNonce
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        return MobilePendingApproval.isValidServerNonce(approval.serverNonce)
            || MeshHexCodec.isValidMeshSlug(cleanBioNonce, minLen: 8, maxLen: 128)
    }

    /// Evaluates fail-closed `Approve` CTA state (`P0-1`, `AGENTS.md` Rule 3):
    /// Whenever signing or approval submission is blocked (`isAirGapHardLocked`, missing verified QR-pinned session,
    /// non-hardware key provenance, or `isSigningBlocked`), returns `isDisabled == true`, `usesVerifiedGreenFill == false`,
    /// `surfaceOpacity == 0.38`, and an honest label (`"Blocked (Air-Gap)"` or `"Signing Blocked"`) + `accessibilityHint`.
    public nonisolated static func resolveApproveCtaState(
        approval: MobilePendingApproval,
        isPreviewMode: Bool = false,
        isSubmitting: Bool = false,
        submissionState: ApprovalSubmissionState = .pending,
        isAirGapHardLocked: Bool = false,
        hasVerifiedQrPinnedSession: Bool = true,
        keyProvenance: KeyOriginProvenance? = nil,
        isSigningBlocked: Bool = false,
        errorMessage: String? = nil
    ) -> ApprovalCtaState {
        let previewActive = isPreviewMode || approval.isLocalPreview
        if previewActive {
            if isSigningBlocked || submissionState == .signingBlocked {
                let detail = errorMessage?.trimmingCharacters(in: .whitespacesAndNewlines)
                return ApprovalCtaState(
                    isBlocked: true,
                    isDisabled: true,
                    label: "Signing Blocked",
                    accessibilityHint: (detail?.isEmpty == false)
                        ? "Approval release is disabled: \(detail!)"
                        : "Approval release is disabled because signing is blocked.",
                    blockReason: .signingBlocked(reason: detail),
                    usesVerifiedGreenFill: false,
                    surfaceOpacity: 0.38
                )
            }
            return ApprovalCtaState(
                isBlocked: false,
                isDisabled: isSubmitting || submissionState == .submitting,
                label: "Approve",
                accessibilityHint: "Simulates a local preview approval without remote desktop mutation.",
                blockReason: nil,
                usesVerifiedGreenFill: true,
                surfaceOpacity: 1.0
            )
        }

        if isAirGapHardLocked {
            return ApprovalCtaState(
                isBlocked: true,
                isDisabled: true,
                label: "Blocked (Air-Gap)",
                accessibilityHint: "Approval release is disabled while Air-Gap Hard Lock is active (0 B network egress). Temporarily unlock Sovereign LAN Pairing in Privacy & Peripherals to sign and submit.",
                blockReason: .airGapHardLocked,
                usesVerifiedGreenFill: false,
                surfaceOpacity: 0.38
            )
        }

        if !hasVerifiedQrPinnedSession {
            return ApprovalCtaState(
                isBlocked: true,
                isDisabled: true,
                label: "Signing Blocked",
                accessibilityHint: "Approval release is disabled because no verified QR-pinned desktop LAN session is active. Pair or switch to a verified desktop node first.",
                blockReason: .missingQrPinnedSession,
                usesVerifiedGreenFill: false,
                surfaceOpacity: 0.38
            )
        }

        if let keyProvenance, !keyProvenance.isAllowedForRemoteApprovalRelease {
            return ApprovalCtaState(
                isBlocked: true,
                isDisabled: true,
                label: "Signing Blocked",
                accessibilityHint: "Approval release is disabled because biometric key provenance '\(keyProvenance.rawValue)' is not hardware-backed Secure Enclave.",
                blockReason: .nonHardwareKeyProvenance(keyProvenance),
                usesVerifiedGreenFill: false,
                surfaceOpacity: 0.38
            )
        }

        if isSigningBlocked || submissionState == .signingBlocked || !hasStructurallyValidLiveChallenge(approval) {
            let detail = errorMessage?.trimmingCharacters(in: .whitespacesAndNewlines)
            return ApprovalCtaState(
                isBlocked: true,
                isDisabled: true,
                label: "Signing Blocked",
                accessibilityHint: (detail?.isEmpty == false)
                    ? "Approval release is disabled: \(detail!)"
                    : "Approval release is disabled because hardware attestation signing or challenge verification is blocked.",
                blockReason: .signingBlocked(reason: detail),
                usesVerifiedGreenFill: false,
                surfaceOpacity: 0.38
            )
        }

        if submissionState == .reconciled {
            return ApprovalCtaState(
                isBlocked: false,
                isDisabled: true,
                label: "Reconciled",
                accessibilityHint: "This approval gate was already resolved or expired on the desktop hub and reconciled via signed poll.",
                blockReason: nil,
                usesVerifiedGreenFill: false,
                surfaceOpacity: 0.55
            )
        }

        return ApprovalCtaState(
            isBlocked: false,
            isDisabled: isSubmitting || submissionState == .submitting,
            label: "Approve",
            accessibilityHint: "Signs this approval once with Secure Enclave hardware attestation and submits over the QR-pinned LAN session.",
            blockReason: nil,
            usesVerifiedGreenFill: true,
            surfaceOpacity: 1.0
        )
    }

    public var body: some View {
        let ctaState = approveCtaState
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if isPreviewMode || approval.isLocalPreview {
                        Text("PREVIEW SANDBOX — DEMO DATA ONLY")
                            .font(SelfwareTypography.monoBadge)
                            .foregroundStyle(SelfwarePalette.stateApproval)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 6)
                            .background(SelfwarePalette.stateApproval.opacity(0.14))
                            .clipShape(RoundedRectangle(cornerRadius: 8))
                    }

                    HStack(spacing: 8) {
                        HonestStatusBadge(approval.toolName.uppercased(), level: .partial)
                        Text(approval.riskLabel)
                            .font(SelfwareTypography.monoCode)
                            .foregroundStyle(SelfwarePalette.textSecondary)
                        Spacer()
                        if isPreviewMode || approval.isLocalPreview {
                            HonestStatusBadge("[PREVIEW ONLY]", level: .partial)
                        } else if ctaState.blockReason == .airGapHardLocked {
                            HonestStatusBadge("AIR-GAP LOCKED", level: .blocked)
                        } else if ctaState.isBlocked || submissionState == .signingBlocked {
                            HonestStatusBadge("SIGNING BLOCKED", level: .blocked)
                        } else if submissionState == .serverRejected {
                            HonestStatusBadge(submissionState.rawValue, level: .blocked)
                        } else if submissionState == .reconciled {
                            HonestStatusBadge(submissionState.rawValue, level: .info)
                        } else {
                            HonestStatusBadge("SE P-256 REQUIRED", level: .info)
                        }
                    }

                    Text(approval.summary)
                        .font(SelfwareTypography.cardTitle)
                        .foregroundStyle(SelfwarePalette.textPrimary)

                    Text("sha256: \(approval.payloadSha256.prefix(24))…")
                        .font(SelfwareTypography.monoCode)
                        .foregroundStyle(SelfwarePalette.textMuted)

                    if !approval.biometricChallengeNonce.isEmpty {
                        Text("challenge: \(approval.biometricChallengeNonce.prefix(24))")
                            .font(SelfwareTypography.monoCode)
                            .foregroundStyle(SelfwarePalette.textMuted)
                    }

                    let effectiveBlockedBanner: String? = {
                        if let errorMessage, !errorMessage.isEmpty {
                            return errorMessage
                        }
                        if ctaState.isBlocked && !isPreviewMode && !approval.isLocalPreview {
                            return "SIGNING BLOCKED · \(ctaState.accessibilityHint)"
                        }
                        return nil
                    }()

                    if let effectiveBlockedBanner, !effectiveBlockedBanner.isEmpty {
                        Text(effectiveBlockedBanner)
                            .font(SelfwareTypography.monoCode.weight(.semibold))
                            .foregroundStyle(SelfwarePalette.stateGuardrail)
                            .padding(12)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(SelfwarePalette.stateGuardrail.opacity(0.14))
                            .overlay(
                                RoundedRectangle(cornerRadius: 10)
                                    .strokeBorder(SelfwarePalette.stateGuardrail.opacity(0.65), lineWidth: 1)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 10))
                            .accessibilityIdentifier("sw.approvalSheet.errorBanner")
                    }

                    // Single-column unified diff: horizontal scroll locked strictly to code block
                    VStack(alignment: .leading, spacing: 6) {
                        Text("UNIFIED DIFF")
                            .font(SelfwareTypography.sectionLabel)
                            .foregroundStyle(SelfwarePalette.textMuted)

                        ScrollView(.horizontal, showsIndicators: true) {
                            VStack(alignment: .leading, spacing: 2) {
                                ForEach(Array(approval.diffOrPreview.components(separatedBy: "\n").enumerated()), id: \.offset) { _, line in
                                    diffLineView(line)
                                }
                            }
                            .padding(12)
                        }
                        .background(SelfwarePalette.oledCanvas)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10)
                                .strokeBorder(SelfwarePalette.oledHairline, lineWidth: 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 10))
                    }

                    if showModifyField {
                        TextField("Constraint or edit note…", text: $modifyNote)
                            .font(SelfwareTypography.body)
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .padding(.horizontal, 14)
                            .frame(minHeight: SelfwareMetrics.minTouchTarget)
                            .background(SelfwarePalette.panelAlt)
                            .overlay(
                                RoundedRectangle(cornerRadius: 10)
                                    .strokeBorder(SelfwarePalette.stateApproval, lineWidth: 1)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 10))
                    }
                }
                .padding(SelfwareMetrics.screenPadding)
            }

            Divider().background(SelfwarePalette.hairline)

            // Sticky thumb-zone permission gate bar (44pt+ targets)
            HStack(spacing: 10) {
                Button {
                    onDecide("deny", nil)
                } label: {
                    Text("Reject")
                        .font(SelfwareTypography.body.weight(.semibold))
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                }
                .buttonStyle(.bordered)
                .tint(SelfwarePalette.stateGuardrail)
                .disabled(isSubmitting)
                .accessibilityIdentifier("sw.approvalSheet.reject")

                Button {
                    if showModifyField {
                        onDecide("modify", modifyNote)
                    } else {
                        SelfwareHaptics.selection()
                        showModifyField = true
                    }
                } label: {
                    Text(showModifyField ? "Send Note" : "Modify")
                        .font(SelfwareTypography.body.weight(.semibold))
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                }
                .buttonStyle(.bordered)
                .tint(SelfwarePalette.stateApproval)
                .disabled(isSubmitting)
                .accessibilityIdentifier("sw.approvalSheet.modify")

                if ctaState.isBlocked {
                    Button {
                        guard !ctaState.isDisabled else { return }
                        onDecide("once", nil)
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: ctaState.blockReason == .airGapHardLocked ? "wifi.slash" : "lock.slash.fill")
                                .font(.footnote.weight(.semibold))
                            Text(ctaState.label)
                                .font(SelfwareTypography.bodySecondary.weight(.semibold))
                                .lineLimit(1)
                                .minimumScaleFactor(0.75)
                        }
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .padding(.horizontal, 10)
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                        .background(
                            RoundedRectangle(cornerRadius: 8, style: .continuous)
                                .fill(SelfwarePalette.panelAlt)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 8, style: .continuous)
                                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                        )
                    }
                    .buttonStyle(.plain)
                    .opacity(ctaState.surfaceOpacity)
                    .disabled(true)
                    .accessibilityLabel(ctaState.label)
                    .accessibilityHint(ctaState.accessibilityHint)
                    .accessibilityIdentifier("sw.approvalSheet.approve")
                } else {
                    Button {
                        guard !ctaState.isDisabled else { return }
                        onDecide("once", nil)
                    } label: {
                        if isSubmitting {
                            ProgressView()
                                .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                        } else {
                            Text(ctaState.label)
                                .font(SelfwareTypography.body.weight(.semibold))
                                .foregroundStyle(SelfwarePalette.inkOnLightFill)
                                .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                        }
                    }
                    .selfwareProminentButton(tint: SelfwarePalette.stateVerified)
                    .disabled(ctaState.isDisabled)
                    .accessibilityLabel(ctaState.label)
                    .accessibilityHint(ctaState.accessibilityHint)
                    .accessibilityIdentifier("sw.approvalSheet.approve")
                }
            }
            .padding(SelfwareMetrics.screenPadding)
            .background(SelfwarePalette.panel)
        }
        .background(SelfwarePalette.panel.ignoresSafeArea())
    }

    private func diffLineView(_ line: String) -> some View {
        let fg: Color
        let bg: Color
        if line.hasPrefix("+") && !line.hasPrefix("+++") {
            fg = SelfwarePalette.stateVerified
            bg = SelfwarePalette.stateVerified.opacity(0.14)
        } else if line.hasPrefix("-") && !line.hasPrefix("---") {
            fg = SelfwarePalette.stateGuardrail
            bg = SelfwarePalette.stateGuardrail.opacity(0.14)
        } else if line.hasPrefix("@@") {
            fg = SelfwarePalette.stateRunning
            bg = SelfwarePalette.stateRunning.opacity(0.10)
        } else {
            fg = SelfwarePalette.oledTextSecondary
            bg = .clear
        }
        return Text(line.isEmpty ? " " : line)
            .font(SelfwareTypography.monoCode)
            .foregroundStyle(fg)
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(bg)
    }
}

// MARK: - App Integration Helpers for `SelfwareSubstrateApp.swift`

/// Drop-in modal sheet wrapper for `SelfwareSubstrateApp.swift` (`case .controlPlane:`) with header,
/// `Done` button, and iPad page-sheet sizing (`Finding B`).
public struct ControlPlaneModalSheetView: View {
    @ObservedObject public var store: ControlPlaneStore
    public let airGapHardLock: Bool
    public let onClose: (() -> Void)?

    public init(
        store: ControlPlaneStore,
        airGapHardLock: Bool,
        onClose: (() -> Void)? = nil
    ) {
        self.store = store
        self.airGapHardLock = airGapHardLock
        self.onClose = onClose
    }

    public var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                SelfwareBrandMarkView(size: 32)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Control Plane")
                        .font(.headline.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("Hardware-Signed Gates · Pinned LAN")
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                }
                Spacer()
                if let onClose {
                    Button("Done", action: onClose)
                        .font(.callout.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        .higTouchTarget()
                        .accessibilityLabel("Close Control Plane")
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 12)
            .background(SelfwarePalette.panel)

            Divider().background(SelfwarePalette.hairline)

            ControlPlaneView(
                store: store,
                airGapHardLock: airGapHardLock,
                isEmbeddedInSheet: true
            )
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
    }
}

/// Drop-in centered hero banner card (`Real-iPad Visual Fix Finding A`) so `PhiMascotView` +
/// `"Speak to become any app."` + subtitle center cleanly across wide `992pt` 13" iPad Air/Pro canvases.
public struct SovereignCenteredHeroBannerView<MascotContent: View>: View {
    public let title: String
    public let subtitle: String
    private let mascotContent: () -> MascotContent

    public init(
        title: String = "Speak to become any app.",
        subtitle: String = "100% on-device voice routing, declarative micro-app synthesis, and AES-256-GCM vault.",
        @ViewBuilder mascotContent: @escaping () -> MascotContent
    ) {
        self.title = title
        self.subtitle = subtitle
        self.mascotContent = mascotContent
    }

    public var body: some View {
        VStack(alignment: .center, spacing: 12) {
            mascotContent()
            Text(title)
                .font(SelfwareTypography.screenTitle)
                .foregroundStyle(SelfwarePalette.textPrimary)
                .multilineTextAlignment(.center)
                .accessibilityIdentifier("sw.hero.headline")
            Text(subtitle)
                .font(SelfwareTypography.bodySecondary)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 560)
        }
        .selfwareHeroCard()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sw.hero.centeredBanner")
    }
}
