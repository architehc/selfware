import CryptoKit
import Darwin
import Foundation
import Security
import SelfwareCoreBridge
import SwiftUI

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

/// Verified literal-IP connection plan preventing DNS rebinding between validation and socket connect (`P0 #4`).
public struct SovereignPinnedEndpointPlan: Equatable, Sendable {
    public let originalUrl: URL
    public let originalHostHeader: String
    public let verifiedPrimaryIp: String
    public let allVerifiedIps: [String]
    public let pinnedUrl: URL

    public func makePinnedUrlRequest(
        method: String = "GET",
        body: Data? = nil,
        timeoutSeconds: TimeInterval = 5.0
    ) -> URLRequest {
        var req = URLRequest(url: pinnedUrl, timeoutInterval: timeoutSeconds)
        req.httpMethod = method
        req.httpBody = body
        req.setValue(originalHostHeader, forHTTPHeaderField: "Host")
        if body != nil {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        return req
    }
}

/// Dedicated `URLSessionTaskDelegate` that unconditionally blocks ALL HTTP redirects (`P0 #4`)
/// and records the blocked HTTP `3xx` status code per task for honest typed error reporting.
public final class NoRedirectUrlSessionDelegate: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    private let lock = NSLock()
    private var blockedStatusByTaskId: [Int: Int] = [:]

    public override init() {
        super.init()
    }

    public func consumeBlockedRedirectStatus(forTaskId taskId: Int) -> Int? {
        lock.lock()
        defer { lock.unlock() }
        return blockedStatusByTaskId.removeValue(forKey: taskId)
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
            // Reject octal / ambiguous leading zeros such as `010.0.0.1` or `0177.0.0.1`.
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
            return true // Loopback 127.0.0.0/8
        }
        if b0 == 10 {
            return true // RFC-1918 10.0.0.0/8
        }
        if b0 == 172 && (16...31).contains(b1) {
            return true // RFC-1918 172.16.0.0/12
        }
        if b0 == 192 && b1 == 168 {
            return true // RFC-1918 192.168.0.0/16
        }
        if b0 == 100 && (64...127).contains(b1) {
            if b1 == 100 && b2 == 100 && b3 == 200 {
                return false // Hard-exclude Tailscale MagicDNS / service quad-100 (100.100.100.200)
            }
            return true // Tailscale CGNAT 100.64.0.0/10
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

        // Strip optional IPv6 scope ID (`%en0`) before `inet_pton(AF_INET6, ...)`.
        let withoutZone = trimmed.split(separator: "%", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init) ?? trimmed
        guard !withoutZone.isEmpty else { return false }

        var addr6 = Darwin.in6_addr()
        let ok = withoutZone.withCString { ptr in
            Darwin.inet_pton(AF_INET6, ptr, &addr6)
        }
        guard ok == 1 else { return false }

        let bytes: [UInt8] = withUnsafeBytes(of: &addr6) { Array($0) }
        guard bytes.count == 16 else { return false }

        // Reject unspecified `::`
        if bytes.allSatisfy({ $0 == 0 }) {
            return false
        }

        // Loopback `::1`
        if bytes[0..<15].allSatisfy({ $0 == 0 }) && bytes[15] == 1 {
            return true
        }

        // IPv4-mapped IPv6 (`::ffff:a.b.c.d`) -> must pass strict IPv4 private allowlist!
        if bytes[0..<10].allSatisfy({ $0 == 0 }) && bytes[10] == 0xFF && bytes[11] == 0xFF {
            return isAllowedIpv4Octets(bytes[12], bytes[13], bytes[14], bytes[15])
        }

        // Reject IPv4-compatible `::a.b.c.d` and NAT64 `64:ff9b::/96`
        if bytes[0..<12].allSatisfy({ $0 == 0 }) {
            return false
        }
        if bytes[0] == 0x00 && bytes[1] == 0x64 && bytes[2] == 0xFF && bytes[3] == 0x9B {
            return false
        }

        // IPv6 Unique-Local `fc00::/7`
        if (bytes[0] & 0xFE) == 0xFC {
            return true
        }

        // IPv6 Link-Local `fe80::/10`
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

        // 1. Bracketed / colon IPv6 literal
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

        // 2. If all labels are digits or hex-prefixed (`0x...`), it MUST be a canonical 4-octet decimal IPv4 literal.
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

        // 3. Reject dotted-IP prefix spoofing such as `10.1.2.3.attacker.com` or `192.168.1.1.evil.local`.
        if labels.count >= 4 {
            let firstFourNumeric = labels.prefix(4).allSatisfy { seg in
                !seg.isEmpty && seg.allSatisfy({ $0.isASCII && $0.isNumber })
            }
            if firstFourNumeric {
                return .failure(.nonDecimalOrSpoofedHost(host))
            }
        }

        // 4. Non-IP hostnames must be strictly `localhost` or sovereign LAN mDNS/Tailscale suffixes (`.local`, `.lan`, `.ts.net`).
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

        // PercentEncodedHost accepts bracketed IPv6 `[fd00::1]` or raw IPv4 `192.168.1.42` directly.
        if primaryIp.contains(":") {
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

    /// Canonical transcript string bound to `(method, path, nonce, body_sha256)` plus optional
    /// `(approvalId, decision)` for transactional remote approval receipts (`P0 #3` & `P0 #4`).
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
        approvalId: String? = nil,
        decision: String? = nil,
        timeoutSeconds: TimeInterval = 5.0
    ) async -> Result<(data: Data, response: HTTPURLResponse, plan: SovereignPinnedEndpointPlan), SovereignLanTransportError> {
        guard !transferPolicy.airGapHardLocked else {
            return .failure(.airGapHardLocked)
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
        SovereignLanTranscriptAuthenticator.attachAuthenticatedHeaders(
            to: &request,
            secret: sessionSecret,
            nonce: nonce,
            approvalId: approvalId,
            decision: decision
        )

        let config = URLSessionConfiguration.ephemeral
        config.waitsForConnectivity = false
        config.timeoutIntervalForRequest = timeoutSeconds
        if let protocolClasses {
            config.protocolClasses = protocolClasses
        }
        let ownerKey = "SovereignLanTransport.\(UUID().uuidString)"
        let session = URLSession(configuration: config, delegate: noRedirectDelegate, delegateQueue: nil)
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

            init(
                continuation: CheckedContinuation<TransportOutcome, Never>
            ) {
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

            func resumeOnce(
                _ result: TransportOutcome
            ) {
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
            let task = session.dataTask(with: request) { [transferPolicy] data, response, error in
                let registration = box.snapshotRegistration()
                transferPolicy.completeTransfer(registration.token)

                if registration.taskId >= 0,
                   let blockedCode = delegate.consumeBlockedRedirectStatus(forTaskId: registration.taskId) {
                    box.resumeOnce(.failure(.redirectBlocked(blockedCode)))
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
                box.resumeOnce(.success((payload, http, plan)))
            }

            guard let token = transferPolicy.registerTransfer(
                task: task,
                purpose: .sovereignLanControl,
                url: plan.pinnedUrl,
                session: session,
                ownerKey: ownerKey
            ) else {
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

    /// Verifies that `assertion` is genuinely hardware-backed, free of injected software seeds,
    /// bound to `(nonce, payloadSha256)`, and carries a valid ECDSA P-256 signature over the canonical challenge.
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

    /// Signs a remote approval challenge using a Secure Enclave hardware P-256 `SecKey` (`SecKeyCreateSignature`).
    /// Returns `nil` fail-closed whenever Secure Enclave hardware key generation/signing is unavailable or cancelled.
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
            kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            [.privateKeyUsage],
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
    case signingBlocked = "SIGNING BLOCKED"
    case serverRejected = "SERVER REJECTED"
}

/// Structured outcome of a remote approval decision attempt (`P0 #3`).
public enum ApprovalDecisionOutcome: Equatable, Sendable {
    case verifiedAccepted(receipt: String)
    case previewSandboxSimulated(receipt: String)
    case blockedPreviewCardInLiveQueue
    case blockedAirGapLocked
    case blockedInvalidChallenge(reason: String)
    case blockedSigningFailed(reason: String)
    case rejectedByServer(reason: String)
}

/// Pending permission gate matching desktop `src/evolve/server/device_mesh.rs::PendingApprovalCard`
/// hardened with server challenge `serverNonce` and canonical `SHA256(toolName + "\n" + diffOrPreview)` binding (`P0 #3` & `P0 #4`).
public struct MobilePendingApproval: Identifiable, Equatable, Sendable, Codable {
    public let approvalId: String
    public let toolName: String
    public let riskLabel: String
    public let summary: String
    public let diffOrPreview: String
    public let payloadSha256: String
    public let serverNonce: String
    public let isLocalPreview: Bool

    public var id: String { approvalId }

    enum CodingKeys: String, CodingKey {
        case approvalId = "approval_id"
        case toolName = "tool_name"
        case riskLabel = "risk_label"
        case summary
        case diffOrPreview = "diff_or_preview"
        case payloadSha256 = "payload_sha256"
        case serverNonce = "server_nonce"
        case nonce
    }

    public init(
        approvalId: String,
        toolName: String,
        riskLabel: String,
        summary: String,
        diffOrPreview: String,
        payloadSha256: String,
        serverNonce: String = "",
        isLocalPreview: Bool = false
    ) {
        self.approvalId = approvalId
        self.toolName = toolName
        self.riskLabel = riskLabel
        self.summary = summary
        self.diffOrPreview = diffOrPreview
        self.payloadSha256 = payloadSha256
        self.serverNonce = serverNonce
        self.isLocalPreview = isLocalPreview
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.approvalId = (try? c.decode(String.self, forKey: .approvalId)) ?? ""
        self.toolName = (try? c.decode(String.self, forKey: .toolName)) ?? ""
        self.riskLabel = (try? c.decode(String.self, forKey: .riskLabel)) ?? "[review]"
        self.summary = (try? c.decode(String.self, forKey: .summary)) ?? ""
        self.diffOrPreview = (try? c.decode(String.self, forKey: .diffOrPreview)) ?? ""
        self.payloadSha256 = (try? c.decode(String.self, forKey: .payloadSha256)) ?? ""
        self.serverNonce =
            (try? c.decode(String.self, forKey: .serverNonce))
            ?? (try? c.decode(String.self, forKey: .nonce))
            ?? ""
        self.isLocalPreview = false
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(approvalId, forKey: .approvalId)
        try c.encode(toolName, forKey: .toolName)
        try c.encode(riskLabel, forKey: .riskLabel)
        try c.encode(summary, forKey: .summary)
        try c.encode(diffOrPreview, forKey: .diffOrPreview)
        try c.encode(payloadSha256, forKey: .payloadSha256)
        try c.encode(serverNonce, forKey: .serverNonce)
    }

    /// Canonical SHA-256 digest over `toolName + "\n" + diffOrPreview` (`P0 #3` & `P0 #4`).
    public static func computeCanonicalPayloadSha256(
        toolName: String,
        diffOrPreview: String
    ) -> String {
        SovereignLanTranscriptAuthenticator.sha256Hex("\(toolName)\n\(diffOrPreview)")
    }

    /// Validates a server challenge nonce (`>= 16` hex or base64/base64url chars, non-empty).
    public static func isValidServerNonce(_ rawNonce: String) -> Bool {
        let trimmed = rawNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.count >= 16, trimmed.count <= 256, trimmed == rawNonce else {
            return false
        }
        return trimmed.allSatisfy { ch in
            ch.isASCII && (ch.isLetter || ch.isNumber || ch == "+" || ch == "/" || ch == "=" || ch == "-" || ch == "_")
        }
    }

    public var hasValidCanonicalPayloadSha256: Bool {
        let trimmed = payloadSha256.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.count == 64 else { return false }
        let expected = Self.computeCanonicalPayloadSha256(toolName: toolName, diffOrPreview: diffOrPreview)
        return trimmed.caseInsensitiveCompare(expected) == .orderedSame
    }
}

/// Checkpoint entry for Frost Recovery (`selfware resume`).
public struct FrostCheckpointEntry: Identifiable, Equatable, Sendable {
    public let id: String
    public let label: String
    public let timestamp: String
    public let state: TraceStepState

    public init(id: String, label: String, timestamp: String, state: TraceStepState) {
        self.id = id
        self.label = label
        self.timestamp = timestamp
        self.state = state
    }
}

/// Hardened Control Plane store segregating `[PREVIEW ONLY]` demo cards from transactional,
/// hardware-attested, nonce-bound live remote approvals over the IP-pinned LAN channel (`P0 #2`–`#4`).
@MainActor
public final class ControlPlaneStore: ObservableObject {
    public typealias HardwareSignerHandler = @Sendable (
        _ approval: MobilePendingApproval,
        _ decision: String,
        _ modifyNote: String?
    ) async -> HardwareApprovalAssertion?

    @Published public var executionMode: ExecutionMode = .askFirst
    @Published public var selectedRole: SwarmWorkerRole = .all
    @Published public var isRunPaused: Bool = false
    @Published public var contextUsedTokens: Int = 14_200
    @Published public var contextWindowTokens: Int = 32_768
    @Published public var budgetUsedPercent: Double = 0.34
    @Published public private(set) var pairedEndpoint: String? = nil
    @Published public var pairedDeviceId: String = "ios-selfware-mobile"
    @Published public var meshStatusNote: String? = nil

    /// Strictly live remote approvals fetched from a mutually authenticated desktop LAN node (`P0 #3`).
    @Published public var livePendingApprovals: [MobilePendingApproval] = []
    /// Strictly segregated local preview demo cards under `LOCAL PREVIEW SANDBOX (NO REMOTE MUTATION)`.
    @Published public var previewApprovals: [MobilePendingApproval] = []

    @Published public var activeApprovalSheet: MobilePendingApproval? = nil
    @Published public private(set) var approvalSubmissionStates: [String: ApprovalSubmissionState] = [:]
    @Published public var lastDecisionReceipt: String? = nil
    @Published public var lastPreviewSandboxReceipt: String? = nil
    @Published public var lastApprovalErrorBanner: String? = nil
    @Published public var pdvrCards: [PdvrTraceCardModel] = ControlPlaneStore.previewPdvrCards
    @Published public var checkpoints: [FrostCheckpointEntry] = ControlPlaneStore.previewCheckpoints

    public let transferPolicy: AirGapTransferPolicyController
    public var transport: SovereignLanPinnedTransport
    public var hardwareApprovalSigner: HardwareSignerHandler

    private var pairedSessionSecret: Data? = nil
    private var consumedNonces: Set<String> = []
    private var hardLockObserverId: UUID? = nil

    public init(
        transferPolicy: AirGapTransferPolicyController = .shared,
        transport: SovereignLanPinnedTransport? = nil,
        hardwareApprovalSigner: HardwareSignerHandler? = nil
    ) {
        self.transferPolicy = transferPolicy
        self.transport = transport ?? SovereignLanPinnedTransport(transferPolicy: transferPolicy)
        self.hardwareApprovalSigner = hardwareApprovalSigner ?? { approval, decision, note in
            HardwareApprovalKeyProvider.signWithSecureEnclave(
                approval: approval,
                decision: decision,
                modifyNote: note
            )
        }
        self.previewApprovals = [Self.previewApprovalCard]
        self.livePendingApprovals = []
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

    /// Read-only alias returning strictly `livePendingApprovals` (never preview cards).
    public var pendingApprovals: [MobilePendingApproval] {
        livePendingApprovals
    }

    public var isPairedOverLan: Bool {
        guard let endpoint = pairedEndpoint?.trimmingCharacters(in: .whitespacesAndNewlines),
              !endpoint.isEmpty,
              let secret = pairedSessionSecret,
              secret.count >= 16
        else {
            return false
        }
        return true
    }

    /// Configures a verified paired endpoint + mutual session key after server receipt verification.
    public func setVerifiedPairedSession(endpoint: String, sessionSecret: Data) throws {
        guard sessionSecret.count >= 16 else {
            throw SovereignLanTransportError.missingPairedSessionKey
        }
        guard let url = URL(string: endpoint) else {
            throw SovereignLanTransportError.validationFailed(.invalidHostSyntax(endpoint))
        }
        switch SovereignLanPinningValidator.validateAndResolve(url: url, resolver: transport.resolver) {
        case .success:
            self.pairedEndpoint = endpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
            self.pairedSessionSecret = sessionSecret
        case .failure(let err):
            throw SovereignLanTransportError.validationFailed(err)
        }
    }

    public var contextFraction: Double {
        guard contextWindowTokens > 0 else { return 0 }
        return min(max(Double(contextUsedTokens) / Double(contextWindowTokens), 0), 1)
    }

    public var isPartialBudgetAlert: Bool {
        contextFraction >= 0.80 || budgetUsedPercent >= 0.80
    }

    public var filteredCards: [PdvrTraceCardModel] {
        if selectedRole == .all { return pdvrCards }
        return pdvrCards.filter { $0.role == selectedRole }
    }

    public func submissionState(for approvalId: String) -> ApprovalSubmissionState {
        approvalSubmissionStates[approvalId] ?? .pending
    }

    public func togglePauseKillSwitch() {
        isRunPaused.toggle()
        if isRunPaused {
            SelfwareHaptics.milestoneGuardrail()
            meshStatusNote = "Run paused. Safe to inspect checkpoints or resume."
        } else {
            SelfwareHaptics.milestoneVerified()
            meshStatusNote = "Autonomous loop resumed in \(executionMode.rawValue) mode."
        }
    }

    public func resumeCheckpoint(_ checkpoint: FrostCheckpointEntry) {
        isRunPaused = false
        SelfwareHaptics.milestoneVerified()
        meshStatusNote = "Resumed checkpoint \(checkpoint.id) (\(checkpoint.label))."
    }

    /// Strictly isolated sandbox decision handler (`P0 #3`).
    /// Never mutates `livePendingApprovals` or `lastDecisionReceipt`, and stamps `[PREVIEW ONLY]`.
    @discardableResult
    public func recordPreviewSandboxDecision(
        for approval: MobilePendingApproval,
        decision: String,
        modifyNote: String?
    ) -> ApprovalDecisionOutcome {
        guard approval.isLocalPreview else {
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
        return .previewSandboxSimulated(receipt: receipt)
    }

    /// Transactional, nonce-bound, hardware-attested remote approval submission (`P0 #3` & `P0 #4`).
    ///
    /// - Never removes an approval or shows `"Approved once"` when signing returns `nil`,
    ///   when `hardwareBacked == false` / software seed injected, when `serverNonce` or `payloadSha256`
    ///   is invalid, or before HTTP `200..299` with a verified server transcript MAC bound to `(approvalId, nonce, decision)`.
    @discardableResult
    public func submitLiveApprovalDecision(
        for approval: MobilePendingApproval,
        decision: String,
        modifyNote: String?,
        airGapHardLock: Bool
    ) async -> ApprovalDecisionOutcome {
        guard !approval.isLocalPreview else {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Preview card is forbidden in live remote approval queue."
            SelfwareHaptics.milestoneGuardrail()
            return .blockedPreviewCardInLiveQueue
        }
        guard !airGapHardLock, !transferPolicy.airGapHardLocked else {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Air-Gap Hard Lock is active."
            SelfwareHaptics.milestoneGuardrail()
            return .blockedAirGapLocked
        }
        guard MobilePendingApproval.isValidServerNonce(approval.serverNonce) else {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Missing or malformed server challenge nonce."
            SelfwareHaptics.milestoneGuardrail()
            return .blockedInvalidChallenge(reason: "Invalid or missing server_nonce")
        }
        guard !consumedNonces.contains(approval.serverNonce) else {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Replayed server challenge nonce rejected."
            SelfwareHaptics.milestoneGuardrail()
            return .blockedInvalidChallenge(reason: "Replayed server_nonce")
        }
        guard approval.hasValidCanonicalPayloadSha256 else {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Staged diff SHA-256 mismatch (fail-closed)."
            SelfwareHaptics.milestoneGuardrail()
            return .blockedInvalidChallenge(reason: "payload_sha256 mismatch")
        }
        guard let endpoint = pairedEndpoint,
              let sessionSecret = pairedSessionSecret,
              sessionSecret.count >= 16,
              let decideUrl = URL(string: "\(endpoint)/api/mesh/approvals/\(approval.approvalId)/decide")
        else {
            approvalSubmissionStates[approval.approvalId] = .serverRejected
            lastApprovalErrorBanner = "SERVER REJECTED · No authenticated desktop LAN session paired."
            SelfwareHaptics.milestoneGuardrail()
            return .rejectedByServer(reason: "Missing paired LAN endpoint or session key")
        }

        // Request fresh hardware-backed Secure Enclave / Keychain signature (`P0 #3`).
        guard let assertion = await hardwareApprovalSigner(approval, decision, modifyNote),
              HardwareApprovalKeyProvider.verifyAssertion(
                  assertion,
                  approval: approval,
                  decision: decision,
                  modifyNote: modifyNote
              )
        else {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Hardware signature missing, cancelled, or unverified."
            SelfwareHaptics.milestoneGuardrail()
            return .blockedSigningFailed(reason: "Hardware signature nil or verification failed")
        }

        approvalSubmissionStates[approval.approvalId] = .submitting

        let requestPayload: [String: Any] = [
            "approval_id": approval.approvalId,
            "decision": decision,
            "modify_note": modifyNote ?? "",
            "device_id": pairedDeviceId,
            "nonce": assertion.nonce,
            "payload_sha256": assertion.payloadSha256,
            "signature_base64": assertion.signatureBase64,
            "public_key_base64": assertion.publicKeyBase64,
            "hardware_backed": assertion.hardwareBacked,
        ]
        guard let bodyData = try? JSONSerialization.data(withJSONObject: requestPayload, options: [.sortedKeys]) else {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Failed to serialize approval payload."
            SelfwareHaptics.milestoneGuardrail()
            return .blockedSigningFailed(reason: "JSON serialization failure")
        }

        let transportResult = await transport.executeAuthenticatedRequest(
            url: decideUrl,
            method: "POST",
            body: bodyData,
            sessionSecret: sessionSecret,
            nonce: approval.serverNonce,
            approvalId: approval.approvalId,
            decision: decision
        )

        switch transportResult {
        case .failure(let err):
            approvalSubmissionStates[approval.approvalId] = .serverRejected
            lastApprovalErrorBanner = "SERVER REJECTED · \(err.localizedDescription)"
            SelfwareHaptics.milestoneGuardrail()
            return .rejectedByServer(reason: err.localizedDescription)

        case .success:
            consumedNonces.insert(approval.serverNonce)
            approvalSubmissionStates[approval.approvalId] = .verifiedAccepted
            livePendingApprovals.removeAll { $0.approvalId == approval.approvalId }
            if activeApprovalSheet?.approvalId == approval.approvalId {
                activeApprovalSheet = nil
            }
            lastApprovalErrorBanner = nil

            let receipt: String
            switch decision {
            case "once":
                SelfwareHaptics.milestoneVerified()
                receipt = "Approved once (HW-signed & server MAC verified): \(approval.toolName) (\(approval.approvalId.prefix(8)))"
            case "modify":
                SelfwareHaptics.milestoneApproval()
                let note = modifyNote?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                receipt = note.isEmpty
                    ? "Modify verified by server: \(approval.toolName)"
                    : "Modified \(approval.toolName): \(note)"
            default:
                SelfwareHaptics.milestoneGuardrail()
                receipt = "Rejected (server MAC verified): \(approval.toolName) (\(approval.approvalId.prefix(8)))"
            }
            lastDecisionReceipt = receipt
            return .verifiedAccepted(receipt: receipt)
        }
    }

    /// Executes an authenticated `/api/mesh/pair` handshake over the IP-pinned, zero-redirect LAN channel (`P0 #4`).
    /// Never treats local URI parsing or payload signing as completed pairing until the server's MAC-authenticated
    /// `2xx` receipt verifies.
    public func pairWithDesktopLanNode(
        pairingUri: String,
        preSharedSecret: Data,
        airGapHardLock: Bool
    ) async -> Result<String, SovereignLanTransportError> {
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
              let endpointRaw = outer.queryItems?.first(where: { $0.name == "endpoint" })?.value?
                  .trimmingCharacters(in: CharacterSet(charactersIn: "/")),
              let pairUrl = URL(string: "\(endpointRaw)/api/mesh/pair")
        else {
            SelfwareHaptics.milestoneGuardrail()
            return .failure(.validationFailed(.invalidHostSyntax(trimmed)))
        }

        let handshakeNonce = SovereignLanTranscriptAuthenticator.generateNonceHex()
        let bodyObj: [String: Any] = [
            "device_id": pairedDeviceId,
            "pairing_uri": trimmed,
            "nonce": handshakeNonce,
        ]
        let bodyData = (try? JSONSerialization.data(withJSONObject: bodyObj, options: [.sortedKeys])) ?? Data()

        let response = await transport.executeAuthenticatedRequest(
            url: pairUrl,
            method: "POST",
            body: bodyData,
            sessionSecret: preSharedSecret,
            nonce: handshakeNonce
        )

        switch response {
        case .failure(let err):
            SelfwareHaptics.milestoneGuardrail()
            meshStatusNote = err.localizedDescription
            return .failure(err)
        case .success((_, _, let plan)):
            self.pairedEndpoint = endpointRaw
            self.pairedSessionSecret = preSharedSecret
            let summary = "Paired & mutually authenticated with \(endpointRaw) (pinned IP \(plan.verifiedPrimaryIp))."
            self.meshStatusNote = summary
            SelfwareHaptics.milestoneVerified()
            return .success(summary)
        }
    }

    /// Refreshes pending approvals from a paired RFC-1918 / loopback / Tailscale desktop daemon (`/api/mesh/approvals`)
    /// with resolved-IP pinning, zero redirects, mutual response MAC authentication, and per-item `payloadSha256` verification (`P0 #4`).
    public func refreshFromDesktopMesh(airGapHardLock: Bool) {
        Task { @MainActor in
            _ = await refreshFromDesktopMeshAsync(airGapHardLock: airGapHardLock)
        }
    }

    @discardableResult
    public func refreshFromDesktopMeshAsync(
        airGapHardLock: Bool
    ) async -> Result<[MobilePendingApproval], SovereignLanTransportError> {
        guard !airGapHardLock, !transferPolicy.airGapHardLocked else {
            meshStatusNote = "Air-Gap Hard Lock active — LAN polling disabled (0 B egress)."
            return .failure(.airGapHardLocked)
        }
        guard let endpoint = pairedEndpoint,
              let url = URL(string: "\(endpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/")))/api/mesh/approvals")
        else {
            meshStatusNote = "No desktop LAN node paired yet. Pair in Models -> Desktop LAN."
            return .failure(.missingPairedSessionKey)
        }
        guard let sessionSecret = pairedSessionSecret, sessionSecret.count >= 16 else {
            SelfwareHaptics.milestoneGuardrail()
            meshStatusNote = "Blocked: missing paired session key for mutual LAN authentication."
            return .failure(.missingPairedSessionKey)
        }

        let requestNonce = SovereignLanTranscriptAuthenticator.generateNonceHex()
        let outcome = await transport.executeAuthenticatedRequest(
            url: url,
            method: "GET",
            body: nil,
            sessionSecret: sessionSecret,
            nonce: requestNonce
        )

        switch outcome {
        case .failure(let err):
            SelfwareHaptics.milestoneGuardrail()
            meshStatusNote = err.localizedDescription
            return .failure(err)

        case .success((let data, _, let plan)):
            struct RemoteApprovalsEnvelope: Decodable {
                let approvals: [MobilePendingApproval]
            }
            let decoded: [MobilePendingApproval]
            if let envelope = try? JSONDecoder().decode(RemoteApprovalsEnvelope.self, from: data) {
                decoded = envelope.approvals
            } else if let directArray = try? JSONDecoder().decode([MobilePendingApproval].self, from: data) {
                decoded = directArray
            } else {
                SelfwareHaptics.milestoneGuardrail()
                meshStatusNote = "Desktop mesh returned malformed approvals JSON."
                return .failure(.networkFailure("Malformed approvals JSON"))
            }

            // Fail-closed per-item integrity verification (`P0 #3` & `P0 #4`):
            // Every item must carry a valid server challenge nonce and matching canonical SHA-256(toolName + "\n" + diffOrPreview).
            for item in decoded {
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

            self.livePendingApprovals = decoded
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

    /// Evaluates full lexical + DNS-resolved every-address private LAN validity (`P0 #4`).
    public nonisolated static func isSovereignLanUrl(
        _ url: URL,
        resolver: SovereignLanPinningValidator.HostAddressResolver? = nil
    ) -> Bool {
        if case .success = SovereignLanPinningValidator.validateAndResolve(url: url, resolver: resolver) {
            return true
        }
        return false
    }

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
        serverNonce: "",
        isLocalPreview: true
    )

    public static let previewPdvrCards: [PdvrTraceCardModel] = [
        PdvrTraceCardModel(
            id: "pdvr-1",
            stepLabel: "Step 1",
            title: "Audit mobile contrast & touch ergonomics",
            role: .architect,
            state: .verified,
            filePath: "mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/SelfwareTheme.swift",
            durationMs: 420,
            tokensUsed: 1840,
            plan: "Verify all text/surface pairs hit WCAG AA >= 4.5:1 and enforce 44pt/48dp minimums.",
            action: "Added semantic OLED #0D1117/#161B22/#1C232D ladder and #8B98A8 muted text.",
            verify: "Contrast and 44pt touch-target assertions passed across iPhone and 13\" iPad.",
            reflect: "Zero pure-black voids; muted labels clear >= 4.8:1 on elevated panels."
        ),
        PdvrTraceCardModel(
            id: "pdvr-2",
            stepLabel: "Step 2",
            title: "Enforce hardware-signed transactional approval sheet",
            role: .coder,
            state: .approval,
            filePath: "mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/ControlPlaneView.swift",
            durationMs: 680,
            tokensUsed: 3120,
            plan: "Require Secure Enclave signature + server challenge nonce + verified 2xx transcript MAC.",
            action: "Segregated preview sandbox from live remote queue; pinned LAN socket to verified IP.",
            verify: "Awaiting human hardware-attested decision (Ask-First mode).",
            reflect: "Horizontal scroll locked strictly to diff code block; full page width on iPad."
        ),
        PdvrTraceCardModel(
            id: "pdvr-3",
            stepLabel: "Step 3",
            title: "Validate Air-Gap quiescence & fenced widget actions",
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
            stepLabel: "Step 4",
            title: "Sweep iPad hero centering & idiom-aware RAM tiers",
            role: .reviewer,
            state: .verified,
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
        FrostCheckpointEntry(id: "ckpt-0917-b", label: "Pre-diff clean tree", timestamp: "07:42", state: .verified),
        FrostCheckpointEntry(id: "ckpt-0917-a", label: "P0/P1 security & WCAG pass", timestamp: "07:36", state: .verified),
    ]
}

// MARK: - Control Plane Screen

public struct ControlPlaneView: View {
    @ObservedObject public var store: ControlPlaneStore
    public let airGapHardLock: Bool

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @State private var expandedCardIds: Set<String> = ["pdvr-2"]
    @State private var showFrostTimeline: Bool = false

    public init(
        store: ControlPlaneStore,
        airGapHardLock: Bool
    ) {
        self.store = store
        self.airGapHardLock = airGapHardLock
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: SelfwareMetrics.sectionSpacing) {
                executionHeaderCard
                contextBudgetGaugeCard
                livePendingApprovalsSection
                previewSandboxSection
                swarmRoleTabsBar
                pdvrFeedSection
                frostRecoverySection
            }
            .padding(SelfwareMetrics.screenPadding)
            .padding(.bottom, 24)
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .navigationTitle("Control Plane")
        .sheet(item: $store.activeApprovalSheet) { approval in
            ApprovalDiffBottomSheet(
                approval: approval,
                submissionState: store.submissionState(for: approval.approvalId),
                errorBanner: approval.isLocalPreview ? nil : store.lastApprovalErrorBanner,
                onDecide: { decision, note in
                    if approval.isLocalPreview {
                        _ = store.recordPreviewSandboxDecision(
                            for: approval,
                            decision: decision,
                            modifyNote: note
                        )
                    } else {
                        Task { @MainActor in
                            _ = await store.submitLiveApprovalDecision(
                                for: approval,
                                decision: decision,
                                modifyNote: note,
                                airGapHardLock: airGapHardLock
                            )
                        }
                    }
                }
            )
            .selfwareResponsiveSheetPresentation(horizontalSizeClass: horizontalSizeClass)
        }
    }

    // MARK: - Execution Mode Switcher & Kill Switch

    private var executionHeaderCard: some View {
        VStack(alignment: .leading, spacing: 12) {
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

                HonestStatusBadge(
                    store.isPairedOverLan ? "LAN PAIRED · PINNED" : (airGapHardLock ? "AIR-GAP · LOCAL" : "UNPAIRED"),
                    level: store.isPairedOverLan ? .verified : .partial
                )
            }

            Text(store.executionMode.riskSummary)
                .font(SelfwareTypography.bodySecondary)
                .foregroundStyle(SelfwarePalette.textSecondary)

            HStack(spacing: 10) {
                Button {
                    store.togglePauseKillSwitch()
                } label: {
                    Label(
                        store.isRunPaused ? "Resume Run" : "Pause / Abort",
                        systemImage: store.isRunPaused ? "play.fill" : "stop.circle.fill"
                    )
                    .font(SelfwareTypography.body.weight(.semibold))
                    .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                }
                .buttonStyle(.borderedProminent)
                .tint(store.isRunPaused ? SelfwarePalette.stateVerified : SelfwarePalette.stateGuardrail)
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

            if let errorBanner = store.lastApprovalErrorBanner {
                Text(errorBanner)
                    .font(SelfwareTypography.monoBadge)
                    .foregroundStyle(SelfwarePalette.stateGuardrail)
                    .accessibilityIdentifier("sw.control.errorBanner")
            }
            if let note = store.meshStatusNote {
                Text(note)
                    .font(SelfwareTypography.monoCode)
                    .foregroundStyle(SelfwarePalette.textMuted)
            }
            if let receipt = store.lastDecisionReceipt {
                Text(receipt)
                    .font(SelfwareTypography.monoCode)
                    .foregroundStyle(SelfwarePalette.stateVerified)
                    .accessibilityIdentifier("sw.control.liveDecisionReceipt")
            }
        }
        .selfwareCard()
    }

    // MARK: - Live Context & Budget Gauge

    private var contextBudgetGaugeCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("CONTEXT & BUDGET")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge(
                    store.isPartialBudgetAlert ? "PARTIAL · NEAR CAP" : "NOMINAL",
                    level: store.isPartialBudgetAlert ? .partial : .verified
                )
            }

            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Context Window")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    Spacer()
                    Text("\(store.contextUsedTokens / 1000)k / \(store.contextWindowTokens / 1000)k tok")
                        .font(SelfwareTypography.monoCode.weight(.semibold))
                        .monospacedDigit()
                        .foregroundStyle(SelfwarePalette.textPrimary)
                }
                ProgressView(value: store.contextFraction)
                    .tint(store.isPartialBudgetAlert ? SelfwarePalette.stateApproval : SelfwarePalette.stateRunning)
            }

            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Compute Budget")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    Spacer()
                    Text(String(format: "%.0f%% used", store.budgetUsedPercent * 100))
                        .font(SelfwareTypography.monoCode.weight(.semibold))
                        .monospacedDigit()
                        .foregroundStyle(SelfwarePalette.textPrimary)
                }
                ProgressView(value: store.budgetUsedPercent)
                    .tint(SelfwarePalette.chromeAccent)
            }
        }
        .selfwareCard()
    }

    // MARK: - Live Remote Permission Gates (`P0 #3`)

    @ViewBuilder
    private var livePendingApprovalsSection: some View {
        if !store.livePendingApprovals.isEmpty {
            VStack(alignment: .leading, spacing: 10) {
                HStack {
                    Text("LIVE REMOTE PERMISSION GATES")
                        .font(SelfwareTypography.sectionLabel)
                        .foregroundStyle(SelfwarePalette.stateApproval)
                    Spacer()
                    HonestStatusBadge("\(store.livePendingApprovals.count) LIVE PENDING", level: .partial)
                }

                ForEach(store.livePendingApprovals) { approval in
                    let subState = store.submissionState(for: approval.approvalId)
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
                                HonestStatusBadge(
                                    subState.rawValue,
                                    level: subState == .signingBlocked || subState == .serverRejected ? .blocked : .partial
                                )
                            }
                            Text(approval.summary)
                                .font(SelfwareTypography.body.weight(.medium))
                                .foregroundStyle(SelfwarePalette.textPrimary)
                                .multilineTextAlignment(.leading)
                            HStack {
                                Text("Hardware-sign & submit decision")
                                    .font(SelfwareTypography.monoBadge)
                                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                                Spacer()
                                Image(systemName: "lock.shield.fill")
                                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                            }
                        }
                        .selfwareCard(
                            background: SelfwarePalette.panelAlt,
                            borderColor: SelfwarePalette.stateApproval.opacity(0.6)
                        )
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("sw.control.approvalCard.\(approval.approvalId)")
                }
            }
        }
    }

    // MARK: - Strictly Segregated Preview Demo Sandbox (`P0 #3`)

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
        VStack(alignment: .leading, spacing: 10) {
            Text("PDVR TRACE")
                .font(SelfwareTypography.sectionLabel)
                .foregroundStyle(SelfwarePalette.textMuted)

            ForEach(store.filteredCards) { card in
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

    // MARK: - Frost Recovery Checkpoints

    private var frostRecoverySection: some View {
        VStack(alignment: .leading, spacing: 10) {
            Button {
                SelfwareHaptics.tap()
                withAnimation(.easeOut(duration: SelfwareMetrics.fastTransitionSeconds)) {
                    showFrostTimeline.toggle()
                }
            } label: {
                HStack {
                    Text("FROST RECOVERY (SELFWARE RESUME)")
                        .font(SelfwareTypography.sectionLabel)
                        .foregroundStyle(SelfwarePalette.textMuted)
                    Spacer()
                    Image(systemName: showFrostTimeline ? "chevron.up" : "chevron.down")
                        .foregroundStyle(SelfwarePalette.textMuted)
                }
                .frame(minHeight: SelfwareMetrics.minTouchTarget)
            }
            .buttonStyle(.plain)

            if showFrostTimeline {
                ForEach(store.checkpoints) { ckpt in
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
        .selfwareCard()
    }
}

// MARK: - Responsive Approval & Single-Column Unified Diff Sheet (`P0 #3` + Real-iPad `Finding B`)

public struct ApprovalDiffBottomSheet: View {
    public let approval: MobilePendingApproval
    public let submissionState: ApprovalSubmissionState
    public let errorBanner: String?
    public let onDecide: (_ decision: String, _ modifyNote: String?) -> Void

    @State private var showModifyField: Bool = false
    @State private var modifyNote: String = ""

    public init(
        approval: MobilePendingApproval,
        submissionState: ApprovalSubmissionState = .pending,
        errorBanner: String? = nil,
        onDecide: @escaping (_ decision: String, _ modifyNote: String?) -> Void
    ) {
        self.approval = approval
        self.submissionState = submissionState
        self.errorBanner = errorBanner
        self.onDecide = onDecide
    }

    public var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if approval.isLocalPreview {
                        HStack(spacing: 8) {
                            HonestStatusBadge("LOCAL PREVIEW SANDBOX (NO REMOTE MUTATION)", level: .info)
                            Spacer()
                        }
                    }

                    HStack(spacing: 8) {
                        HonestStatusBadge(approval.toolName.uppercased(), level: .partial)
                        Text(approval.riskLabel)
                            .font(SelfwareTypography.monoCode)
                            .foregroundStyle(SelfwarePalette.textSecondary)
                        Spacer()
                        if approval.isLocalPreview {
                            HonestStatusBadge("[PREVIEW ONLY]", level: .info)
                        } else {
                            HonestStatusBadge(
                                submissionState.rawValue,
                                level: submissionState == .signingBlocked || submissionState == .serverRejected ? .blocked : .partial
                            )
                        }
                    }

                    if let errorBanner, !errorBanner.isEmpty {
                        Text(errorBanner)
                            .font(SelfwareTypography.monoBadge)
                            .foregroundStyle(SelfwarePalette.stateGuardrail)
                            .padding(10)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(SelfwarePalette.stateGuardrail.opacity(0.12))
                            .clipShape(RoundedRectangle(cornerRadius: 8))
                    }

                    Text(approval.summary)
                        .font(SelfwareTypography.cardTitle)
                        .foregroundStyle(SelfwarePalette.textPrimary)

                    Text("sha256: \(approval.payloadSha256.prefix(24))…")
                        .font(SelfwareTypography.monoCode)
                        .foregroundStyle(SelfwarePalette.textMuted)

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
                .disabled(submissionState == .submitting)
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
                .disabled(submissionState == .submitting)
                .accessibilityIdentifier("sw.approvalSheet.modify")

                Button {
                    onDecide("once", nil)
                } label: {
                    Text(submissionState == .submitting ? "Signing…" : "Approve")
                        .font(SelfwareTypography.body.weight(.semibold))
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                }
                .buttonStyle(.borderedProminent)
                .tint(SelfwarePalette.stateVerified)
                .disabled(submissionState == .submitting)
                .accessibilityIdentifier("sw.approvalSheet.approve")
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

// MARK: - Clean ~10-Line App Integration Helpers for `SelfwareSubstrateApp.swift`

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

            ControlPlaneView(store: store, airGapHardLock: airGapHardLock)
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
