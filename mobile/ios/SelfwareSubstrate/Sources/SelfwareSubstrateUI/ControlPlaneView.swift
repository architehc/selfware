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
    case tailnetOptInRequired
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
            return "Air-Gap Hard Lock is active (LAN polling blocked; OS egress unmeasured)."
        case .tailnetOptInRequired:
            return "Blocked: Tailscale overlay (100.64.0.0/10 or *.ts.net) requires Sovereign Tailnet opt-in in Control Plane."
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
/// verifies TLS `ServerTrust` against the canonical hostname (`P1 #5`), and records blocked `3xx` codes.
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
        didReceive challenge: URLAuthenticationChallenge,
        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
        guard challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust,
              let serverTrust = challenge.protectionSpace.serverTrust
        else {
            completionHandler(.performDefaultHandling, nil)
            return
        }
        let canonicalHost = (task.originalRequest?.url?.host ?? challenge.protectionSpace.host)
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
            completionHandler(.useCredential, URLCredential(trust: serverTrust))
        } else {
            completionHandler(.cancelAuthenticationChallenge, nil)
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
        approvalId: String? = nil,
        decision: String? = nil,
        timeoutSeconds: TimeInterval = 5.0,
        allowTailnet: Bool = false
    ) async -> Result<(data: Data, response: HTTPURLResponse, plan: SovereignPinnedEndpointPlan), SovereignLanTransportError> {
        guard !transferPolicy.airGapHardLocked else {
            return .failure(.airGapHardLocked)
        }
        guard sessionSecret.count >= 16 else {
            return .failure(.missingPairedSessionKey)
        }
        if !allowTailnet && AirGapNetworkController.isTailscaleEndpointUrl(url.absoluteString) {
            return .failure(.tailnetOptInRequired)
        }

        let plan: SovereignPinnedEndpointPlan
        switch SovereignLanPinningValidator.validateAndResolve(url: url, resolver: resolver) {
        case .success(let verifiedPlan):
            if !allowTailnet && verifiedPlan.allVerifiedIps.contains(where: { AirGapNetworkController.isTailscaleCgnatIp($0) }) {
                return .failure(.tailnetOptInRequired)
            }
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
            let task = session.dataTask(with: request) { [transferPolicy] data, response, error in
                let registration = box.snapshotRegistration()
                transferPolicy.completeTransfer(registration.token)

                if registration.taskId >= 0,
                   let blockedCode = delegate.consumeBlockedRedirectStatus(forTaskId: registration.taskId)
                {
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

// MARK: - Unified Production + Preview-Sandbox Control Plane Store (DeviceMeshHub + Pinned LAN)

/// Transactional hardware-backed Control Plane controller uniting:
/// - Real `DeviceMeshHub` wire protocol (`POST /api/mesh/pair`, signed `GET /api/mesh/approvals`,
///   `POST /api/mesh/approvals/:id/decide` with Secure Enclave P-256 attestation via `AirGapNetworkController`)
/// - Mutually HMAC-authenticated `SovereignLanPinnedTransport` + `AirGapTransferPolicyController`
/// - Honest Production defaults (`pendingApprovals = []`, `pdvrCards = []`, `checkpoints = []`,
///   `contextUsedTokens = nil` -> `"UNMEASURED"`, `budgetUsedPercent = nil` -> `"UNMEASURED"`)
/// - Isolated Preview Sandbox (`-SELFWARE_CONTROL_PREVIEW` or explicit toggle) that never calls FFI or alters `PrivacyLedger`.
@MainActor
public final class ControlPlaneStore: ObservableObject {
    public static let previewLaunchArgument = "-SELFWARE_CONTROL_PREVIEW"

    public typealias HardwareSignerHandler = @Sendable (
        _ approval: MobilePendingApproval,
        _ decision: String,
        _ modifyNote: String?
    ) async -> HardwareApprovalAssertion?

    @Published public var executionMode: ExecutionMode = .askFirst
    @Published public var selectedRole: SwarmWorkerRole = .all

    // Explicit Preview Sandbox mode flag (`false` by default in production)
    @Published public private(set) var isPreviewMode: Bool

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
    /// Explicit opt-in Sovereign Tailnet overlay policy (`false` = strict RFC-1918 + loopback LAN only, matching Lean 4 `LM1`).
    @Published public var sovereignTailnetOptIn: Bool = false
    /// Live interactive Big-Brain Mesh Hub telemetry (`nil` / unmeasured until verified over pinned TLS).
    @Published public private(set) var lastMeshHealth: MeshHealthEnvelope? = nil
    @Published public private(set) var lastMeshHealthError: String? = nil
    @Published public private(set) var isCheckingMeshHealth: Bool = false
    @Published public private(set) var lastMeshOffloadOutcome: MeshOffloadOutcome? = nil
    @Published public private(set) var isRunningMeshOffload: Bool = false
    @Published public internal(set) var lastVaultSyncAck: MeshVaultSyncAckEnvelope? = nil
    @Published public internal(set) var lastVaultSyncError: String? = nil
    @Published public private(set) var isSyncingVaultDelta: Bool = false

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
    @Published public var activeRecoveryGuidance: SubstrateRecoveryGuidance? = nil
    @Published public var pendingLegacyMigrationReport: LegacyIdentityDetectionReport? = nil
    @Published public var legacyMigrationStatusNote: String? = nil
    @Published public private(set) var isRepairingEnrollment: Bool = false
    @Published public private(set) var isMigratingLegacyIdentity: Bool = false
    @Published public private(set) var isSubmittingDecision: Bool = false
    @Published public private(set) var isPairingInFlight: Bool = false
    @Published public private(set) var isPrivacyLedgerDegraded: Bool = false
    public var ledgerDegraded: Bool {
        get {
            isPrivacyLedgerDegraded
                || networkController.isPrivacyLedgerDegraded
                || (client?.isPrivacyLedgerDegraded ?? false)
        }
        set {
            isPrivacyLedgerDegraded = newValue
            if newValue {
                networkController.markPrivacyLedgerDegraded()
            }
        }
    }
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
    private var consumedNonces: Set<String> = []
    private var consumedApprovalIds: Set<String> = []
    private var hardLockObserverId: UUID? = nil

    public var onRollbackCheckpoint: ((FrostCheckpointEntry) async -> Result<String, Error>)?
    public var onCancelActiveOperation: (() -> Void)?
    public var onLedgerUpdated: ((PrivacyLedger) -> Void)?

    public init(
        arguments: [String] = ProcessInfo.processInfo.arguments,
        networkController: AirGapNetworkController? = nil,
        client: (any SelfwareSubstrateManaging)? = nil,
        biometricSigner: (any BiometricAssertionSigning)? = nil,
        backgroundExecutor: SubstrateBackgroundExecutor = SubstrateBackgroundExecutor()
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
        self.networkController = networkController ?? AirGapNetworkController(initiallyHardLocked: true)
        self.client = client
        let resolvedSigner = biometricSigner ?? SecureEnclaveBiometricKeyManager(vaultClient: client)
        (resolvedSigner as? SecureEnclaveBiometricKeyManager)?.bindVaultClient(client)
        self.biometricSigner = resolvedSigner
        self.backgroundExecutor = backgroundExecutor
    }

    public init(
        transferPolicy: AirGapTransferPolicyController,
        transport: SovereignLanPinnedTransport? = nil,
        hardwareApprovalSigner: HardwareSignerHandler? = nil,
        arguments: [String] = []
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
        self.showsSegregatedPreviewSandboxSection = true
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
        (self.biometricSigner as? SecureEnclaveBiometricKeyManager)?.bindVaultClient(client)
        if let onRollbackCheckpoint {
            self.onRollbackCheckpoint = onRollbackCheckpoint
        }
        if let onCancelActiveOperation {
            self.onCancelActiveOperation = onCancelActiveOperation
        }
        if let onLedgerUpdated {
            self.onLedgerUpdated = onLedgerUpdated
        }
    }

    /// Configures a verified QR-pinned endpoint + desktop Ed25519 public key + mutual session key (`P0 #4` & `P1 #5`).
    public func setVerifiedPairedSession(
        endpoint: String,
        sessionSecret: Data,
        desktopPubkeyHex: String = ""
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
        case .failure(let err):
            throw SovereignLanTransportError.validationFailed(err)
        }
    }

    public func clearPairedSession() {
        self.pairedEndpoint = nil
        self.pairedDesktopPublicKeyHex = nil
        self.pairedDesktopFingerprintHex = nil
        self.pairedSessionSecret = nil
        self.qrPinnedMeshSession = nil
        self.pendingApprovals = []
        if self.activeApprovalSheet?.isLocalPreview != true {
            self.activeApprovalSheet = nil
        }
        self.approvalSubmissionStates.removeAll()
        self.consumedNonces.removeAll()
        self.consumedApprovalIds.removeAll()
        self.lastMeshHealth = nil
        self.lastMeshHealthError = nil
        self.lastMeshOffloadOutcome = nil
        self.lastVaultSyncAck = nil
        self.lastVaultSyncError = nil
        self.lastDecisionReceipt = nil
        self.lastDecisionError = nil
        self.lastApprovalErrorBanner = nil
        self.meshStatusNote = nil
        self.networkController.setPinnedTlsCertSha256Hex(nil)
        self.client?.clearQrPinnedSession()
    }

    /// Records an honest fail-closed vault sync refusal without transmitting synthetic placeholder bytes (`P1 #5`).
    public func recordVaultSyncUnavailable(_ reason: String) {
        self.lastVaultSyncAck = nil
        self.lastVaultSyncError = reason
        self.meshStatusNote = reason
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
        return true
    }

    public var hasMutualHmacPairedSession: Bool {
        if let secret = pairedSessionSecret, secret.count >= 16, hasVerifiedQrPinnedSession {
            return true
        }
        return false
    }

    /// Explicitly switches between Live Production Mode (`false`) and isolated Preview Sandbox Mode (`true`).
    public func setPreviewMode(_ enabled: Bool) {
        guard isPreviewMode != enabled else { return }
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
        guard !isPreviewMode else { return false }
        return hasVerifiedQrPinnedSession
    }

    public var canAbortActiveOperation: Bool {
        if isPreviewMode { return true }
        return isOperationActive || activeOperationId != nil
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

        let opId = activeOperationId ?? 0
        let rc = client?.cancelOperation(opId) ?? -1
        onCancelActiveOperation?()
        activeOperationId = nil
        isOperationActive = false
        isRunPaused = true
        SelfwareHaptics.milestoneGuardrail()
        if rc >= 0 {
            meshStatusNote = "Abort signal sent to native operation #\(opId)."
        } else {
            meshStatusNote = "Cancellation requested, but native handle was unavailable."
        }
    }

    public func resumeCheckpoint(_ checkpoint: FrostCheckpointEntry) {
        Task { @MainActor in
            _ = await self.resumeCheckpointAsync(checkpoint)
        }
    }

    @discardableResult
    public func resumeCheckpointAsync(_ checkpoint: FrostCheckpointEntry) async -> Result<String, Error> {
        if isPreviewMode {
            previewIsRunPaused = false
            SelfwareHaptics.milestoneVerified()
            let msg = "Preview sandbox resumed demo checkpoint \(checkpoint.id) (no vault FFI invoked)."
            previewStatusNote = msg
            return .success(msg)
        }

        if let onRollbackCheckpoint {
            let outcome = await onRollbackCheckpoint(checkpoint)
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
            isRunPaused = false
            lastDecisionError = nil
            let summary = "Recovered \(reverted.name) to encrypted vault snapshot v\(reverted.version)."
            meshStatusNote = summary
            SelfwareHaptics.milestoneVerified()
            return .success(summary)
        } catch {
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
        guard !consumedApprovalIds.contains(approval.approvalId) else {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Approval already consumed (single-use; replay refused)."
            lastDecisionError = lastApprovalErrorBanner
            SelfwareHaptics.milestoneGuardrail()
            return .blockedInvalidChallenge(reason: "Replayed approval_id")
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

        if !sovereignTailnetOptIn && Self.isTailscaleEndpoint(endpoint) {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · \(MeshQrScanError.tailnetOptInRequired.localizedDescription)"
            lastDecisionError = lastApprovalErrorBanner
            SelfwareHaptics.milestoneGuardrail()
            return .rejectedByServer(reason: MeshQrScanError.tailnetOptInRequired.localizedDescription)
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

        guard let assertion = await hardwareApprovalSigner(approval, canonicalDecision, modifyNote),
              HardwareApprovalKeyProvider.verifyAssertion(
                  assertion,
                  approval: approval,
                  decision: canonicalDecision,
                  modifyNote: modifyNote
              )
        else {
            approvalSubmissionStates[approval.approvalId] = .signingBlocked
            lastApprovalErrorBanner = "SIGNING BLOCKED · Hardware signature missing, cancelled, or unverified."
            lastDecisionError = lastApprovalErrorBanner
            SelfwareHaptics.milestoneGuardrail()
            return .blockedSigningFailed(reason: "Hardware signature nil or verification failed")
        }

        approvalSubmissionStates[approval.approvalId] = .submitting
        isSubmittingDecision = true
        defer { isSubmittingDecision = false }

        let requestPayload: [String: Any] = [
            "approval_id": approval.approvalId,
            "decision": canonicalDecision,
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
            lastDecisionError = lastApprovalErrorBanner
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
            decision: canonicalDecision,
            allowTailnet: sovereignTailnetOptIn
        )

        switch transportResult {
        case .failure(let err):
            approvalSubmissionStates[approval.approvalId] = .serverRejected
            lastApprovalErrorBanner = "SERVER REJECTED · \(err.localizedDescription)"
            lastDecisionError = lastApprovalErrorBanner
            SelfwareHaptics.milestoneGuardrail()
            return .rejectedByServer(reason: err.localizedDescription)

        case .success((let responseData, _, _)):
            let commitNowMs = UInt64(Date().timeIntervalSince1970 * 1000)
            let verifiedAck: MeshDecideAckEnvelope
            do {
                verifiedAck = try JSONDecoder().decode(MeshDecideAckEnvelope.self, from: responseData)
                try verifiedAck.verifyForCommit(
                    expectedApproval: approval,
                    requestedDecision: canonicalDecision,
                    expectedDesktopPublicKeyHex: pinnedSession.desktopPubkeyHex,
                    expectedDeviceId: pairedDeviceId,
                    expectedHubId: pinnedSession.hubId ?? approval.hubId,
                    nowUnixMs: commitNowMs
                )
                if let client = self.client {
                    guard let rawDecideJson = String(data: responseData, encoding: .utf8) else {
                        throw SelfwareCoreError.decodingFailed(
                            operation: "sw_mobile_record_network_outcome",
                            detail: "Invalid UTF-8 in /decide response body"
                        )
                    }
                    let estHdr = AirGapNetworkController.estimateHttpHeaderAndLineTxBytes(
                        for: URLRequest(url: decideUrl)
                    )
                    let measBody = UInt64(max(0, bodyData.count))
                    let decideOutcome = NetworkSocketOutcome(
                        purpose: "mesh_decide",
                        url: decideUrl.absoluteString,
                        method: "POST",
                        statusCode: 200,
                        txBytes: estHdr + measBody,
                        rxBytes: UInt64(responseData.count),
                        estimatedHeaderTxBytes: estHdr,
                        measuredBodyTxBytes: measBody,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: false,
                        hardLocked: false,
                        deviceId: pairedDeviceId,
                        decideResponseJson: rawDecideJson,
                        expectedApprovalId: approval.approvalId,
                        expectedDecision: canonicalDecision,
                        expectedPayloadSha256: approval.payloadSha256
                    )
                    do {
                        if let updatedLedger = try await backgroundExecutor.run({ try client.recordNetworkOutcome(decideOutcome) }) {
                            onLedgerUpdated?(updatedLedger)
                        }
                    } catch {
                        self.isPrivacyLedgerDegraded = true
                        self.networkController.markPrivacyLedgerDegraded(error: error)
                        throw error
                    }
                }
            } catch {
                approvalSubmissionStates[approval.approvalId] = .serverRejected
                lastApprovalErrorBanner = "SERVER REJECTED · \(error.localizedDescription)"
                lastDecisionError = lastApprovalErrorBanner
                SelfwareHaptics.milestoneGuardrail()
                SelfwareVoiceOverAnnouncer.announce("Desktop approval rejected: \(error.localizedDescription)")
                return .rejectedByServer(reason: error.localizedDescription)
            }

            consumedNonces.insert(approval.serverNonce)
            let normalizedBioNonce = approval.biometricChallengeNonce
                .trimmingCharacters(in: .whitespacesAndNewlines)
                .lowercased()
            if !normalizedBioNonce.isEmpty {
                consumedNonces.insert(normalizedBioNonce)
            }
            consumedApprovalIds.insert(approval.approvalId)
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
                SelfwareVoiceOverAnnouncer.announce("Approval committed once for \(approval.toolName).")
            } else {
                SelfwareHaptics.milestoneGuardrail()
                receipt = "Rejected (TOCTOU & server MAC verified): \(approval.toolName) (\(approval.approvalId.prefix(8)))"
                SelfwareVoiceOverAnnouncer.announce("Rejected approval for \(approval.toolName).")
            }
            lastDecisionReceipt = receipt
            return .verifiedAccepted(receipt: receipt)
        }
    }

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
              let endpointRaw = outer.queryItems?.first(where: { $0.name == "endpoint" || $0.name == "ep" })?.value?
                  .trimmingCharacters(in: CharacterSet(charactersIn: "/ ")),
              !endpointRaw.isEmpty,
              let pairUrl = URL(string: "\(endpointRaw)/api/mesh/pair")
        else {
            SelfwareHaptics.milestoneGuardrail()
            return .failure(.validationFailed(.invalidHostSyntax(trimmed)))
        }

        // Enforce Strict-LAN Tailnet opt-in gate BEFORE staging pending session or initiating network I/O!
        if let rawHost = URL(string: endpointRaw)?.host?.trimmingCharacters(in: CharacterSet(charactersIn: "[]")).lowercased(),
           rawHost.hasSuffix(".ts.net"),
           !MeshQrPairingPayloadValidator.isCanonicalTailscaleMagicDnsHost(rawHost)
        {
            SelfwareHaptics.milestoneGuardrail()
            return .failure(.validationFailed(.invalidHostSyntax(rawHost)))
        }
        if !sovereignTailnetOptIn && Self.isTailscaleEndpoint(endpointRaw) {
            SelfwareHaptics.milestoneGuardrail()
            meshStatusNote = SovereignLanTransportError.tailnetOptInRequired.localizedDescription
            return .failure(.tailnetOptInRequired)
        }

        // P1 #5: Require QR-pinned desktop Ed25519 public key (`pk` / `desktop_pubkey_hex`) in pairing QR URI!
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

        let previousSession = self.qrPinnedMeshSession
        let previousEndpoint = self.pairedEndpoint
        let previousPk = self.pairedDesktopPublicKeyHex
        let previousFp = self.pairedDesktopFingerprintHex
        let previousSecret = self.pairedSessionSecret

        let pendingSession = QrPinnedMeshSession(
            endpoint: endpointRaw,
            desktopPubkeyHex: rawDesktopPk,
            desktopFingerprintHex: String(computedFp.prefix(16)),
            deviceId: pairedDeviceId,
            desktopAckVerified: false
        )
        self.qrPinnedMeshSession = pendingSession

        let handshakeNonce = SovereignLanTranscriptAuthenticator.generateNonceHex()
        let bodyObj: [String: Any] = [
            "device_id": pairedDeviceId,
            "pairing_uri": trimmed,
            "desktop_public_key_hex": rawDesktopPk,
            "nonce": handshakeNonce,
        ]
        let bodyData = (try? JSONSerialization.data(withJSONObject: bodyObj, options: [.sortedKeys])) ?? Data()

        let response = await transport.executeAuthenticatedRequest(
            url: pairUrl,
            method: "POST",
            body: bodyData,
            sessionSecret: preSharedSecret,
            nonce: handshakeNonce,
            allowTailnet: sovereignTailnetOptIn
        )

        switch response {
        case .failure(let err):
            // Transactional rollback of pending pairing state on transport/MAC failure
            self.qrPinnedMeshSession = previousSession
            self.pairedEndpoint = previousEndpoint
            self.pairedDesktopPublicKeyHex = previousPk
            self.pairedDesktopFingerprintHex = previousFp
            self.pairedSessionSecret = previousSecret
            SelfwareHaptics.milestoneGuardrail()
            meshStatusNote = err.localizedDescription
            return .failure(err)
        case .success((let ackData, _, let plan)):
            if let ackObj = try? JSONSerialization.jsonObject(with: ackData) as? [String: Any],
               let serverPk = (ackObj["desktop_public_key_hex"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
               !serverPk.isEmpty,
               serverPk.caseInsensitiveCompare(rawDesktopPk) != .orderedSame
            {
                self.qrPinnedMeshSession = previousSession
                self.pairedEndpoint = previousEndpoint
                self.pairedDesktopPublicKeyHex = previousPk
                self.pairedDesktopFingerprintHex = previousFp
                self.pairedSessionSecret = previousSecret
                SelfwareHaptics.milestoneGuardrail()
                return .failure(.missingQrPinnedSession)
            }
            var verifiedSession = pendingSession
            verifiedSession.desktopAckVerified = true
            self.qrPinnedMeshSession = verifiedSession
            self.pairedEndpoint = endpointRaw
            self.pairedDesktopPublicKeyHex = rawDesktopPk
            self.pairedDesktopFingerprintHex = String(computedFp.prefix(16))
            self.pairedSessionSecret = preSharedSecret
            let summary = "Paired & mutually authenticated with \(endpointRaw) (pinned IP \(plan.verifiedPrimaryIp))."
            self.meshStatusNote = summary
            SelfwareHaptics.milestoneVerified()
            return .success(summary)
        }
    }

    @discardableResult
    public func refreshFromDesktopMeshAsync(
        airGapHardLock: Bool
    ) async -> Result<[MobilePendingApproval], SovereignLanTransportError> {
        guard !airGapHardLock, !transferPolicy.airGapHardLocked else {
            meshStatusNote = "Air-Gap Hard Lock active — LAN polling disabled (OS egress unmeasured)."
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
        if !sovereignTailnetOptIn && Self.isTailscaleEndpoint(endpoint) {
            SelfwareHaptics.milestoneGuardrail()
            meshStatusNote = SovereignLanTransportError.tailnetOptInRequired.localizedDescription
            return .failure(.tailnetOptInRequired)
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
            nonce: requestNonce,
            allowTailnet: sovereignTailnetOptIn
        )

        switch outcome {
        case .failure(let err):
            SelfwareHaptics.milestoneGuardrail()
            meshStatusNote = err.localizedDescription
            return .failure(err)

        case .success((let data, _, let plan)):
            let decoded: [MobilePendingApproval]
            let envelopeHubId: String?
            do {
                if let envelope = try? JSONDecoder().decode(MeshApprovalsPollEnvelope.self, from: data) {
                    guard let envHub = envelope.hubId, !envHub.isEmpty,
                          let envPk = envelope.desktopPublicKeyHex, !envPk.isEmpty,
                          let envSig = envelope.desktopSignatureHex, !envSig.isEmpty
                    else {
                        SelfwareHaptics.milestoneGuardrail()
                        meshStatusNote = "Blocked poll envelope missing mandatory desktop signature fields."
                        return .failure(.networkFailure("Poll envelope missing mandatory desktop signature fields"))
                    }
                    decoded = envelope.approvals
                    envelopeHubId = envHub
                } else {
                    decoded = try JSONDecoder().decode([MobilePendingApproval].self, from: data)
                    envelopeHubId = nil
                }
            } catch {
                SelfwareHaptics.milestoneGuardrail()
                meshStatusNote = "Blocked unauthenticated or malformed desktop approvals: \(error.localizedDescription)"
                return .failure(.networkFailure(error.localizedDescription))
            }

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
                do {
                    _ = try item.verifyDesktopSignature(
                        expectedDesktopPublicKeyHex: pinnedSession.desktopPubkeyHex,
                        expectedHubId: pinnedSession.hubId ?? envelopeHubId
                    )
                } catch {
                    SelfwareHaptics.milestoneGuardrail()
                    meshStatusNote = "Blocked unauthenticated desktop approval '\(item.approvalId)': \(error.localizedDescription)"
                    return .failure(.tamperedApprovalPayload(item.approvalId))
                }
            }

            self.pendingApprovals = decoded
            for item in decoded where self.approvalSubmissionStates[item.approvalId] == nil {
                self.approvalSubmissionStates[item.approvalId] = .pending
            }
            self.meshStatusNote = "Synced \(decoded.count) verified approval(s) from \(plan.verifiedPrimaryIp)."
            if !decoded.isEmpty {
                SelfwareHaptics.milestoneApproval()
                SelfwareVoiceOverAnnouncer.announce("\(decoded.count) verified desktop approval request\(decoded.count == 1 ? "" : "s") pending.")
            }
            return .success(decoded)
        }
    }

    // MARK: - Real Desktop DeviceMeshHub Pairing (`POST /api/mesh/pair`)

    public func pairDesktopNode(
        pairingUri: String,
        deviceName: String = "Selfware iOS"
    ) async -> Result<MeshPairAckEnvelope, Error> {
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

        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let deviceId = pairedDeviceId
        let signer = biometricSigner
        let net = networkController
        let exec = backgroundExecutor
        let tailnetOptIn = sovereignTailnetOptIn

        do {
            // Enforce Strict-LAN Tailnet opt-in gate BEFORE DNS resolution, FFI, or Secure Enclave hardware enrollment!
            if let outer = URLComponents(string: pairingUri.trimmingCharacters(in: .whitespacesAndNewlines)),
               let epRaw = outer.queryItems?.first(where: {
                   let key = $0.name.lowercased()
                   return key == "ep" || key == "endpoint"
               })?.value?.trimmingCharacters(in: .whitespacesAndNewlines),
               !epRaw.isEmpty
            {
                if let epHost = URL(string: epRaw)?.host?.trimmingCharacters(in: CharacterSet(charactersIn: "[]")).lowercased(),
                   epHost.hasSuffix(".ts.net"),
                   !MeshQrPairingPayloadValidator.isCanonicalTailscaleMagicDnsHost(epHost)
                {
                    throw MeshProtocolError.invalidEndpoint(
                        "Blocked: pairing URI contains malformed Tailscale MagicDNS hostname '\(epHost)'."
                    )
                }
                if !tailnetOptIn && Self.isTailscaleEndpoint(epRaw) {
                    throw MeshQrScanError.tailnetOptInRequired
                }
            }

            // P0 #4 + P1 #5: Pre-flight validate sovereign LAN/loopback/Tailscale endpoint & HTTPS scheme
            // BEFORE touching FFI or enrolling Secure Enclave hardware keys (`AGENTS.md` Rule 5).
            let validatedEndpoint = try await exec.run {
                ModelManagerView.extractAndValidatePairingEndpoint(
                    from: pairingUri,
                    allowTailnet: tailnetOptIn,
                    resolver: { host in try net.resolveHostAddresses(host) }
                )
            }
            guard validatedEndpoint != nil else {
                throw MeshProtocolError.invalidEndpoint(
                    "Blocked: pairing URI is malformed or resolves outside private RFC-1918 / loopback / Tailscale LAN."
                )
            }

            // P1 #5: Parse & require QR-pinned desktop Ed25519 public key + endpoint BEFORE enrollment or network I/O!
            let parsedQr = try await exec.run {
                try client.meshParsePairingUri(pairingUri, unixMs: nowMs, allowTailnet: tailnetOptIn)
            }
            let pinnedQrEndpoint = parsedQr.endpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/ "))
            if !tailnetOptIn && Self.isTailscaleEndpoint(pinnedQrEndpoint) {
                throw MeshQrScanError.tailnetOptInRequired
            }
            let pinnedQrDesktopPk = parsedQr.desktopPublicKeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            guard !pinnedQrEndpoint.isEmpty,
                  MeshHexCodec.isValidLowerOrUpperHex(pinnedQrDesktopPk, byteCount: 32)
            else {
                throw MeshProtocolError.missingQrPinnedSession(
                    "QR pairing URI must contain a valid sovereign LAN endpoint and 64-hex desktop Ed25519 public key."
                )
            }

            let resolvedTlsPin = parsedQr.pinnedTlsCertSha256Hex
                ?? MeshParsedPairingUri.extractTlsFingerprintFromUri(pairingUri)
            let pendingSession = QrPinnedMeshSession(
                endpoint: pinnedQrEndpoint,
                desktopPubkeyHex: pinnedQrDesktopPk,
                desktopFingerprintHex: parsedQr.fingerprint,
                deviceId: deviceId,
                pinnedAtUnixMs: nowMs,
                desktopAckVerified: false,
                pinnedTlsCertSha256Hex: resolvedTlsPin
            )
            self.qrPinnedMeshSession = pendingSession
            net.setPinnedTlsCertSha256Hex(resolvedTlsPin)

            let enrollment = try await signer.enrollHardwareBiometricKey(
                deviceId: deviceId,
                timestampMs: nowMs
            )
            guard enrollment.provenance.isAllowedForRemoteApprovalRelease else {
                throw MeshProtocolError.untrustedBiometricKeyProvenance(enrollment.provenance)
            }
            let trustedRoots = signer.trustedAppAttestRootCertsDer
            // P0 #1: Enforce genuine DCAppAttestService CBOR + X.509 binding (`apple_app_attest_cbor_v1`); refuse any self-signed or stub enrollment proof!
            try enrollment.verifyPlatformAppAttestBinding(
                expectedDeviceId: deviceId,
                expectedPlatform: "ios",
                trustedRootCertsDer: trustedRoots
            )

            let handshake = try await exec.run {
                try client.pairLanNode(
                    pairingUri: pairingUri,
                    deviceId: deviceId,
                    deviceName: deviceName,
                    platform: "ios",
                    timestampMs: nowMs,
                    hardwareEnrollment: enrollment,
                    allowTailnet: tailnetOptIn,
                    trustedAppAttestRootCertsDer: trustedRoots
                )
            }

            let trimmedEndpoint = handshake.endpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/ "))
            let rawPairUrl = handshake.pairUrl.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                ? "\(trimmedEndpoint)/api/mesh/pair"
                : handshake.pairUrl.trimmingCharacters(in: .whitespacesAndNewlines)
            if !tailnetOptIn && (Self.isTailscaleEndpoint(trimmedEndpoint) || Self.isTailscaleEndpoint(rawPairUrl)) {
                throw MeshQrScanError.tailnetOptInRequired
            }
            guard !trimmedEndpoint.isEmpty,
                  trimmedEndpoint.caseInsensitiveCompare(pinnedQrEndpoint) == .orderedSame,
                  handshake.desktopPublicKeyHex.caseInsensitiveCompare(pinnedQrDesktopPk) == .orderedSame,
                  let pairUrl = URL(string: rawPairUrl)
            else {
                throw MeshProtocolError.missingQrPinnedSession(
                    "Handshake output diverged from QR-pinned endpoint or desktop Ed25519 public key."
                )
            }

            var wireBody = handshake.requestBody
            wireBody["attestation_format"] = .string(enrollment.attestationFormat)
            wireBody["biometric_key_algorithm"] = .string(enrollment.algorithm)
            wireBody["biometric_pubkey_hex"] = .string(enrollment.p256PublicKeyX963Hex)
            wireBody["biometric_p256_pubkey_hex"] = .string(enrollment.p256PublicKeyX963Hex)
            wireBody["biometric_p256_spki_hex"] = .string(enrollment.p256PublicKeyDerHex)
            wireBody["biometric_enrollment_signature_hex"] = .string(enrollment.biometricEnrollmentSignatureHex)
            wireBody["biometric_modality"] = .string(enrollment.biometricModality)
            wireBody["key_provenance"] = .string(enrollment.provenance.rawValue)
            wireBody["hardware_backed"] = .bool(true)
            if let popSig = enrollment.biometricPopSignatureHex, !popSig.isEmpty {
                wireBody["biometric_pop_signature_hex"] = .string(popSig)
            }
            if let objB64 = enrollment.appAttestObjectB64 {
                wireBody["app_attest_object_b64"] = .string(objB64)
            }
            if let keyId = enrollment.appAttestKeyId {
                wireBody["app_attest_key_id"] = .string(keyId)
            }
            if let clientJson = enrollment.appAttestClientDataJson {
                wireBody["app_attest_client_data_json"] = .string(clientJson)
            }
            if let nonceHex = enrollment.challengeNonceHex {
                wireBody["challenge_nonce_hex"] = .string(nonceHex)
            }
            var mergedAttest = enrollment.buildHardwareAttestationJsonValueMap()
            if case .object(let existingAttest) = wireBody["biometric_hardware_attestation"] {
                for (k, v) in existingAttest where mergedAttest[k] == nil {
                    mergedAttest[k] = v
                }
            }
            wireBody["biometric_hardware_attestation"] = .object(mergedAttest)
            let bodyData = try JSONEncoder().encode(wireBody)

            // P1 #5: `recordOutcomeOnCompletion: false` so HTTP TX+RX and desktop ack verification are recorded ONCE.
            let response = try await net.performMeshRequest(
                url: pairUrl,
                method: "POST",
                body: bodyData,
                purpose: "lan_pairing",
                pinnedTlsCertSha256Hex: resolvedTlsPin,
                recordOutcomeOnCompletion: false,
                allowTailnet: tailnetOptIn
            )

            guard (200..<300).contains(response.statusCode) else {
                let detail = Self.extractWireErrorDetail(from: response.body)
                do {
                    _ = try await exec.run {
                        try net.recordOutcome(
                            NetworkSocketOutcome(
                                purpose: "lan_pairing",
                                url: pairUrl.absoluteString,
                                resolvedIp: response.resolvedIp,
                                method: "POST",
                                statusCode: response.statusCode,
                                txBytes: response.txBytes,
                                rxBytes: response.rxBytes,
                                estimatedHeaderTxBytes: response.estimatedHeaderTxBytes,
                                measuredBodyTxBytes: response.measuredBodyTxBytes,
                                txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                                blocked: false,
                                blockReason: "http_status_\(response.statusCode)",
                                hardLocked: false
                            )
                        )
                    }
                } catch {
                    self.isPrivacyLedgerDegraded = true
                }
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
                do {
                    _ = try await exec.run {
                        try net.recordOutcome(
                            NetworkSocketOutcome(
                                purpose: "lan_pairing",
                                url: pairUrl.absoluteString,
                                resolvedIp: response.resolvedIp,
                                method: "POST",
                                statusCode: response.statusCode,
                                txBytes: response.txBytes,
                                rxBytes: response.rxBytes,
                                estimatedHeaderTxBytes: response.estimatedHeaderTxBytes,
                                measuredBodyTxBytes: response.measuredBodyTxBytes,
                                txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                                blocked: true,
                                blockReason: "invalid_desktop_ack",
                                hardLocked: false
                            )
                        )
                    }
                } catch {
                    self.isPrivacyLedgerDegraded = true
                }
                throw error
            }

            let verifiedOutcome = NetworkSocketOutcome(
                purpose: "lan_pairing_verified",
                url: pairUrl.absoluteString,
                resolvedIp: response.resolvedIp,
                method: "POST",
                statusCode: response.statusCode,
                txBytes: response.txBytes,
                rxBytes: response.rxBytes,
                estimatedHeaderTxBytes: response.estimatedHeaderTxBytes,
                measuredBodyTxBytes: response.measuredBodyTxBytes,
                txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                blocked: false,
                hardLocked: false,
                deviceId: handshake.deviceId,
                devicePublicKeyHex: handshake.devicePublicKeyHex,
                timestampMs: handshake.timestampMs,
                desktopPublicKeyHex: ack.desktopPublicKeyHex,
                desktopFingerprintHex: ack.desktopFingerprintHex,
                desktopSignatureHex: ack.desktopSignatureHex
            )
            let recordedLedger: PrivacyLedger?
            do {
                recordedLedger = try await exec.run {
                    try net.recordOutcome(verifiedOutcome)
                }
            } catch {
                self.isPrivacyLedgerDegraded = true
                throw error
            }
            if let recordedLedger {
                onLedgerUpdated?(recordedLedger)
            } else if let refreshedLedger = try? await exec.run({ try client.privacyLedger() }) {
                onLedgerUpdated?(refreshedLedger)
            }

            var activeSession = pendingSession
            activeSession.desktopAckVerified = true
            activeSession.hubId = ack.hubId
            self.qrPinnedMeshSession = activeSession
            self.pairedEndpoint = trimmedEndpoint
            self.pairedDesktopPublicKeyHex = ack.desktopPublicKeyHex.lowercased()
            self.pairedDesktopFingerprintHex = ack.desktopFingerprintHex.lowercased()
            self.lastDecisionError = nil
            self.meshStatusNote =
                "Verified LAN pair with \(trimmedEndpoint) (desktop fp \(ack.desktopFingerprintHex.prefix(12))…)"
            SelfwareHaptics.milestoneVerified()
            return .success(ack)
        } catch {
            // Transactional rollback of pending pairing state on any failure
            self.qrPinnedMeshSession = previousSession
            self.pairedEndpoint = previousEndpoint
            self.pairedDesktopPublicKeyHex = previousPk
            self.pairedDesktopFingerprintHex = previousFp
            net.setPinnedTlsCertSha256Hex(previousSession?.pinnedTlsCertSha256Hex)
            if previousSession == nil {
                (client as? SelfwareSubstrateClient)?.clearQrPinnedSession()
            }
            self.lastDecisionError = error.localizedDescription
            self.meshStatusNote = "Pairing failed: \(error.localizedDescription)"
            self.handleEnrollmentOrSigningError(error, protectedStateChanged: false)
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
        if isPairedEndpointBlockedByStrictLanPolicy {
            meshStatusNote = MeshQrScanError.tailnetOptInRequired.localizedDescription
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
        if !sovereignTailnetOptIn && Self.isTailscaleEndpoint(rawEndpoint) {
            let err = MeshQrScanError.tailnetOptInRequired
            lastDecisionError = err.localizedDescription
            meshStatusNote = err.localizedDescription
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
            let response = try await net.performMeshRequest(
                url: url,
                method: "GET",
                headers: signedHeaders.httpHeaders,
                body: nil,
                purpose: "mesh_poll",
                pinnedTlsCertSha256Hex: pinnedSession.pinnedTlsCertSha256Hex,
                recordOutcomeOnCompletion: false,
                allowTailnet: sovereignTailnetOptIn
            )
            guard (200..<300).contains(response.statusCode) else {
                let detail = Self.extractWireErrorDetail(from: response.body)
                do {
                    _ = try await exec.run {
                        try net.recordOutcome(
                            NetworkSocketOutcome(
                                purpose: "mesh_poll",
                                url: url.absoluteString,
                                resolvedIp: response.resolvedIp,
                                method: "GET",
                                statusCode: response.statusCode,
                                txBytes: response.txBytes,
                                rxBytes: response.rxBytes,
                                estimatedHeaderTxBytes: response.estimatedHeaderTxBytes,
                                measuredBodyTxBytes: 0,
                                txAccountingBasis: NetworkSocketOutcome.estimatedBasis,
                                blocked: false,
                                blockReason: "http_status_\(response.statusCode)",
                                hardLocked: false
                            )
                        )
                    }
                } catch {
                    self.isPrivacyLedgerDegraded = true
                }
                throw MeshProtocolError.httpStatusRejected(response.statusCode, detail: detail)
            }

            let envelope = try JSONDecoder().decode(MeshApprovalsPollEnvelope.self, from: response.body)
            try envelope.verifyDesktopSignatures(
                expectedDesktopPublicKeyHex: pinnedSession.desktopPubkeyHex,
                expectedDeviceId: signedHeaders.deviceId,
                requestTimestampMs: signedHeaders.timestampMs,
                expectedHubId: pinnedSession.hubId,
                requireEnvelopeSignature: true
            )
            let cardsJsonStr: String? = {
                guard !envelope.approvals.isEmpty,
                      let rawObj = try? JSONSerialization.jsonObject(with: response.body) as? [String: Any],
                      let rawCards = rawObj["approvals"],
                      let cardsData = try? JSONSerialization.data(withJSONObject: rawCards)
                else {
                    return nil
                }
                return String(data: cardsData, encoding: .utf8)
            }()
            let pollOutcome = NetworkSocketOutcome(
                purpose: "mesh_poll",
                url: url.absoluteString,
                resolvedIp: response.resolvedIp,
                method: "GET",
                statusCode: response.statusCode,
                txBytes: response.txBytes,
                rxBytes: response.rxBytes,
                estimatedHeaderTxBytes: response.estimatedHeaderTxBytes,
                measuredBodyTxBytes: 0,
                txAccountingBasis: NetworkSocketOutcome.estimatedBasis,
                blocked: false,
                hardLocked: false,
                deviceId: signedHeaders.deviceId,
                timestampMs: signedHeaders.timestampMs,
                approvalCardsJson: cardsJsonStr
            )
            let pollLedger: PrivacyLedger?
            do {
                pollLedger = try await exec.run {
                    try net.recordOutcome(pollOutcome)
                }
            } catch {
                self.isPrivacyLedgerDegraded = true
                throw error
            }
            let decodedApprovals = envelope.approvals.filter { item in
                let normalizedNonce = item.biometricChallengeNonce
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                    .lowercased()
                return !item.isLocalPreview
                    && item.previewSandbox != true
                    && !self.consumedApprovalIds.contains(item.approvalId)
                    && (item.serverNonce.isEmpty || !self.consumedNonces.contains(item.serverNonce))
                    && (normalizedNonce.isEmpty || !self.consumedNonces.contains(normalizedNonce))
            }
            let decodedCount = decodedApprovals.count
            self.pendingApprovals = decodedApprovals
            for item in decodedApprovals where self.approvalSubmissionStates[item.approvalId] == nil {
                self.approvalSubmissionStates[item.approvalId] = .pending
            }
            self.lastDecisionError = nil
            self.meshStatusNote = "Synced \(decodedCount) live approval(s) from \(url.host ?? "LAN")."
            if let pollLedger {
                onLedgerUpdated?(pollLedger)
            } else if let refreshedLedger = try? await exec.run({ try client.privacyLedger() }) {
                onLedgerUpdated?(refreshedLedger)
            }
            if !decodedApprovals.isEmpty {
                SelfwareHaptics.milestoneApproval()
                SelfwareVoiceOverAnnouncer.announce("\(decodedCount) verified desktop approval request\(decodedCount == 1 ? "" : "s") pending.")
            }
            return .success(decodedApprovals)
        } catch {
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

        guard !approval.isLocalPreview && approval.previewSandbox != true else {
            let err = MeshProtocolError.previewSandboxRejected("Preview sandbox card is forbidden in live approval commit path.")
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
        if !sovereignTailnetOptIn && Self.isTailscaleEndpoint(rawEndpoint) {
            let err = MeshQrScanError.tailnetOptInRequired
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

        if consumedApprovalIds.contains(approval.approvalId)
            || consumedNonces.contains(trimmedNonce)
            || (!approval.serverNonce.isEmpty && consumedNonces.contains(approval.serverNonce))
        {
            let err = MeshProtocolError.decideAckInvalid(
                "Approval '\(approval.approvalId)' was already consumed (single-use; replay refused)."
            )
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

            var wireBody = signedBundle.requestBody
            if wireBody["biometric_challenge_nonce"] == nil {
                wireBody["biometric_challenge_nonce"] = .string(trimmedNonce)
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
                pinnedTlsCertSha256Hex: pinnedSession.pinnedTlsCertSha256Hex,
                recordOutcomeOnCompletion: false,
                allowTailnet: sovereignTailnetOptIn
            )
            guard (200..<300).contains(response.statusCode) else {
                let detail = Self.extractWireErrorDetail(from: response.body)
                do {
                    _ = try await exec.run {
                        try net.recordOutcome(
                            NetworkSocketOutcome(
                                purpose: "mesh_decide",
                                url: decideUrl.absoluteString,
                                resolvedIp: response.resolvedIp,
                                method: "POST",
                                statusCode: response.statusCode,
                                txBytes: response.txBytes,
                                rxBytes: response.rxBytes,
                                estimatedHeaderTxBytes: response.estimatedHeaderTxBytes,
                                measuredBodyTxBytes: response.measuredBodyTxBytes,
                                txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                                blocked: false,
                                blockReason: "http_status_\(response.statusCode)",
                                hardLocked: false
                            )
                        )
                    }
                } catch {
                    self.isPrivacyLedgerDegraded = true
                }
                throw MeshProtocolError.httpStatusRejected(response.statusCode, detail: detail)
            }

            let commitNowMs = UInt64(Date().timeIntervalSince1970 * 1000)
            let ack = try JSONDecoder().decode(MeshDecideAckEnvelope.self, from: response.body)
            try ack.verifyForCommit(
                expectedApproval: approval,
                requestedDecision: canonicalDecision,
                expectedDesktopPublicKeyHex: pinnedSession.desktopPubkeyHex,
                expectedDeviceId: deviceId,
                expectedHubId: pinnedSession.hubId ?? approval.hubId,
                nowUnixMs: commitNowMs
            )

            // P1 #4 / M3: Pass raw `decide_response_json` through `client.recordNetworkOutcome` (`sw_mobile_record_network_outcome`
            // hardened FFI verifier) BEFORE mutating UI approval state (`pendingApprovals` / `activeApprovalSheet`)!
            guard let rawDecideJson = String(data: response.body, encoding: .utf8) else {
                throw SelfwareCoreError.decodingFailed(
                    operation: "sw_mobile_record_network_outcome",
                    detail: "Non-UTF-8 /decide response body"
                )
            }
            let decideOutcome = NetworkSocketOutcome(
                purpose: "mesh_decide",
                url: decideUrl.absoluteString,
                resolvedIp: response.resolvedIp,
                method: "POST",
                statusCode: response.statusCode,
                txBytes: response.txBytes,
                rxBytes: response.rxBytes,
                estimatedHeaderTxBytes: response.estimatedHeaderTxBytes,
                measuredBodyTxBytes: response.measuredBodyTxBytes,
                txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                blocked: false,
                hardLocked: false,
                deviceId: deviceId,
                timestampMs: commitNowMs,
                decideResponseJson: rawDecideJson,
                expectedApprovalId: approval.approvalId,
                expectedDecision: canonicalDecision,
                expectedPayloadSha256: approval.payloadSha256
            )
            let decideLedger: PrivacyLedger?
            do {
                decideLedger = try await exec.run {
                    try net.recordOutcome(decideOutcome)
                }
            } catch {
                self.isPrivacyLedgerDegraded = true
                throw error
            }

            consumedApprovalIds.insert(approval.approvalId)
            consumedNonces.insert(trimmedNonce)
            if !approval.serverNonce.isEmpty {
                consumedNonces.insert(approval.serverNonce)
            }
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
                SelfwareVoiceOverAnnouncer.announce("Hardware-attested approval committed for \(approval.toolName).")
            } else {
                SelfwareHaptics.milestoneGuardrail()
                lastDecisionReceipt =
                    "Rejected on desktop hub: \(approval.toolName) (\(approval.approvalId.prefix(8)))"
                SelfwareVoiceOverAnnouncer.announce("Rejected approval for \(approval.toolName) on desktop hub.")
            }

            if let decideLedger {
                onLedgerUpdated?(decideLedger)
            } else if let refreshedLedger = try? await exec.run({ try client.privacyLedger() }) {
                onLedgerUpdated?(refreshedLedger)
            }
            return .success(ack)
        } catch {
            failDecisionKeepingPending(approvalId: approval.approvalId, error: error)
            return .failure(error)
        }
    }

    // MARK: - Sovereign Mesh Health (`GET /api/mesh/health`), Big-Brain Offload (`POST /api/mesh/offload`) & Encrypted CRDT Vault Sync (`POST /api/mesh/vault/sync`)

    /// Returns `true` iff `rawEndpoint` uses Tailscale CGNAT (`100.64.0.0/10` \ `100.100.100.200`) or `*.ts.net`.
    public nonisolated static func isTailscaleEndpoint(_ rawEndpoint: String) -> Bool {
        MeshQrPairingPayloadValidator.isTailscaleEndpointUrl(rawEndpoint)
    }

    /// Returns `true` when the active paired endpoint requires Sovereign Tailnet opt-in that is currently disabled.
    public var isPairedEndpointBlockedByStrictLanPolicy: Bool {
        guard let ep = pairedEndpoint?.trimmingCharacters(in: .whitespacesAndNewlines), !ep.isEmpty else {
            return false
        }
        return !sovereignTailnetOptIn && Self.isTailscaleEndpoint(ep)
    }

    /// Verifies live desktop `GET /api/mesh/health` over pinned TLS (0 redirects, 0 B WAN egress)
    /// and validates the desktop Ed25519 signature over `selfware-mesh-health:v1:...` plus timestamp freshness.
    @discardableResult
    public func checkDesktopMeshHealth(
        airGapHardLock: Bool = false
    ) async -> Result<MeshHealthEnvelope, Error> {
        isCheckingMeshHealth = true
        defer { isCheckingMeshHealth = false }

        guard !airGapHardLock, !networkController.isHardLocked else {
            let err = MeshProtocolError.airGapHardLocked
            lastMeshHealth = nil
            lastMeshHealthError = err.localizedDescription
            meshStatusNote = "Air-Gap Hard Lock active — /api/mesh/health blocked."
            return .failure(err)
        }
        guard hasVerifiedQrPinnedSession,
              let pinnedSession = qrPinnedMeshSession,
              let rawEndpoint = pairedEndpoint?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawEndpoint.isEmpty
        else {
            let err = MeshProtocolError.missingQrPinnedSession(
                "Refusing /api/mesh/health check without an active verified QR-pinned session."
            )
            lastMeshHealth = nil
            lastMeshHealthError = err.localizedDescription
            meshStatusNote = err.localizedDescription
            return .failure(err)
        }
        if !sovereignTailnetOptIn && Self.isTailscaleEndpoint(rawEndpoint) {
            let err = MeshQrScanError.tailnetOptInRequired
            lastMeshHealth = nil
            lastMeshHealthError = err.localizedDescription
            meshStatusNote = err.localizedDescription
            return .failure(err)
        }
        let cleanBase = rawEndpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard cleanBase.caseInsensitiveCompare(pinnedSession.endpoint) == .orderedSame,
              let healthUrl = URL(string: "\(cleanBase)/api/mesh/health")
        else {
            let err = MeshProtocolError.invalidEndpoint(rawEndpoint)
            lastMeshHealth = nil
            lastMeshHealthError = err.localizedDescription
            return .failure(err)
        }

        do {
            let response = try await networkController.performMeshRequest(
                url: healthUrl,
                method: "GET",
                headers: [:],
                body: nil,
                purpose: "mesh_health",
                pinnedTlsCertSha256Hex: pinnedSession.pinnedTlsCertSha256Hex,
                recordOutcomeOnCompletion: true,
                timeoutInterval: 5.0,
                allowTailnet: sovereignTailnetOptIn
            )
            guard (200..<300).contains(response.statusCode) else {
                let detail = Self.extractWireErrorDetail(from: response.body)
                throw MeshProtocolError.httpStatusRejected(response.statusCode, detail: detail)
            }
            let envelope = try JSONDecoder().decode(MeshHealthEnvelope.self, from: response.body)
            let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
            try envelope.verifyDesktopSignature(
                expectedDesktopPublicKeyHex: pinnedSession.desktopPubkeyHex,
                expectedHubId: pinnedSession.hubId,
                expectedTlsCertSha256Hex: pinnedSession.pinnedTlsCertSha256Hex,
                nowUnixMs: nowMs
            )
            lastMeshHealth = envelope
            lastMeshHealthError = nil
            meshStatusNote = "Desktop hub \(envelope.hubId) healthy (TLS pinned · LAN local)."
            return .success(envelope)
        } catch {
            lastMeshHealth = nil
            lastMeshHealthError = error.localizedDescription
            meshStatusNote = "Desktop health check failed: \(error.localizedDescription)"
            return .failure(error)
        }
    }

    /// Escalates heavy synthesis to desktop `POST /api/mesh/offload` over pinned TLS + Ed25519
    /// request signing & response signature verification, falling back to local
    /// FunctionGemma-270M ONLY when a real `localFg270mFallback` callback executes and returns
    /// non-empty output (`0 B` WAN egress, `AGENTS.md` Rule 3).
    public func offloadToDesktopMesh(
        prompt: String,
        systemPrompt: String? = nil,
        model: String? = nil,
        maxTokens: Int? = 1024,
        temperature: Float? = 0.2,
        timeoutSeconds: TimeInterval = 20.0,
        airGapHardLock: Bool = false,
        localFg270mFallback: (@Sendable (MeshOffloadFallbackReason, String) async -> String?)? = nil
    ) async -> MeshOffloadOutcome {
        isRunningMeshOffload = true
        defer { isRunningMeshOffload = false }

        func fallback(_ reason: MeshOffloadFallbackReason, detail: String) async -> MeshOffloadOutcome {
            let rawLocalOut = await localFg270mFallback?(reason, detail)
            let trimmedLocalOut = rawLocalOut?.trimmingCharacters(in: .whitespacesAndNewlines)
            let didFallbackLocally = (trimmedLocalOut?.isEmpty == false)
            let localOut = didFallbackLocally ? rawLocalOut : nil
            if didFallbackLocally {
                meshStatusNote = "Offload fell back to local FG-270M (\(reason.rawValue)): \(detail)"
            } else {
                meshStatusNote = "Offload blocked (\(reason.rawValue)): \(detail) (no local GGUF loaded)"
            }
            let outcome = MeshOffloadOutcome(
                servedByDesktop: false,
                desktopResponse: nil,
                fallbackToLocalFg270m: didFallbackLocally,
                fallbackReason: reason,
                fallbackDetail: detail,
                localFg270mOutput: localOut,
                cloudBytesSent: 0
            )
            lastMeshOffloadOutcome = outcome
            return outcome
        }

        if airGapHardLock || networkController.isHardLocked {
            return await fallback(.airGapHardLocked, detail: "Air-Gap Hard Lock active.")
        }
        guard hasVerifiedQrPinnedSession,
              let pinnedSession = qrPinnedMeshSession,
              let rawEndpoint = pairedEndpoint?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawEndpoint.isEmpty,
              let client
        else {
            return await fallback(.unpairedSession, detail: "No verified QR-pinned desktop hub paired.")
        }
        if !sovereignTailnetOptIn && Self.isTailscaleEndpoint(rawEndpoint) {
            return await fallback(
                .unpairedSession,
                detail: "Tailscale overlay blocked in Strict LAN mode — enable Sovereign Tailnet opt-in."
            )
        }
        let cleanBase = rawEndpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard cleanBase.caseInsensitiveCompare(pinnedSession.endpoint) == .orderedSame,
              let offloadUrl = URL(string: "\(cleanBase)/api/mesh/offload")
        else {
            return await fallback(.unpairedSession, detail: "Paired endpoint diverged from QR-pinned session.")
        }

        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let reqId = "offload_\(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(16).lowercased())"
        let deviceId = pairedDeviceId
        let exec = backgroundExecutor

        do {
            let signedReq = try await exec.run {
                try client.signMeshOffloadRequest(
                    endpoint: cleanBase,
                    deviceId: deviceId,
                    requestId: reqId,
                    prompt: prompt,
                    systemPrompt: systemPrompt,
                    model: model,
                    maxTokens: maxTokens,
                    temperature: temperature,
                    timestampMs: nowMs
                )
            }
            let bodyData = try JSONEncoder().encode(signedReq)
            let response = try await networkController.performMeshRequest(
                url: offloadUrl,
                method: "POST",
                headers: [:],
                body: bodyData,
                purpose: "mesh_offload",
                pinnedTlsCertSha256Hex: pinnedSession.pinnedTlsCertSha256Hex,
                recordOutcomeOnCompletion: true,
                timeoutInterval: max(2.0, timeoutSeconds),
                allowTailnet: sovereignTailnetOptIn
            )
            if response.statusCode == 503 {
                let errCode = (try? JSONSerialization.jsonObject(with: response.body) as? [String: Any])?["error"] as? String
                if errCode == "cloud_upstream_blocked" {
                    return await fallback(
                        .cloudUpstreamBlocked,
                        detail: "Desktop refused non-sovereign cloud upstream (503 cloud_upstream_blocked)."
                    )
                }
            }
            guard (200..<300).contains(response.statusCode) else {
                let rawDetail = Self.extractWireErrorDetail(from: response.body)
                let detail = rawDetail.isEmpty ? "HTTP \(response.statusCode)" : rawDetail
                return await fallback(.httpRejected, detail: detail)
            }
            let decoded = try JSONDecoder().decode(MeshOffloadResponseEnvelope.self, from: response.body)
            try decoded.verifyDesktopSignature(
                expectedDeviceId: deviceId,
                expectedRequestId: reqId,
                expectedDesktopPublicKeyHex: pinnedSession.desktopPubkeyHex
            )
            meshStatusNote = "Big-Brain offload served by \(decoded.model) (\(decoded.privacyTier) · LAN local)."
            let outcome = MeshOffloadOutcome(
                servedByDesktop: true,
                desktopResponse: decoded,
                fallbackToLocalFg270m: false,
                fallbackReason: nil,
                fallbackDetail: nil,
                localFg270mOutput: nil,
                cloudBytesSent: 0
            )
            lastMeshOffloadOutcome = outcome
            return outcome
        } catch let urlErr as URLError {
            let reason: MeshOffloadFallbackReason = (urlErr.code == .timedOut)
                ? .timeout
                : .desktopUnreachableOrAsleep
            return await fallback(reason, detail: urlErr.localizedDescription)
        } catch let netErr as AirGapNetworkError {
            if case .hardLockEngaged = netErr {
                return await fallback(.airGapHardLocked, detail: netErr.localizedDescription)
            }
            let msg = netErr.localizedDescription
            let reason: MeshOffloadFallbackReason = msg.localizedCaseInsensitiveContains("timed out")
                ? .timeout
                : .desktopUnreachableOrAsleep
            return await fallback(reason, detail: msg)
        } catch {
            return await fallback(.invalidSignatureOrPayload, detail: error.localizedDescription)
        }
    }

    /// Uploads an opaque `SWMV\x01` AES-256-GCM encrypted CRDT vault delta to desktop
    /// `POST /api/mesh/vault/sync` over pinned TLS + Ed25519 signing (`0 B` WAN egress).
    @discardableResult
    public func syncEncryptedVaultDeltaToDesktop(
        appId: String,
        artifactKind: String,
        version: UInt64,
        encryptedSwmvBlob: Data,
        airGapHardLock: Bool = false
    ) async -> Result<MeshVaultSyncAckEnvelope, Error> {
        isSyncingVaultDelta = true
        defer { isSyncingVaultDelta = false }

        guard MeshProtocolSchemas.isValidEncryptedSwmvBlob(encryptedSwmvBlob) else {
            let err = MeshProtocolError.invalidEndpoint(
                "Vault delta must be a non-zero encrypted SWMV\\x01 blob (33 B .. 4 MiB; zero-byte placeholder ciphertext rejected)."
            )
            lastVaultSyncAck = nil
            lastVaultSyncError = err.localizedDescription
            meshStatusNote = err.localizedDescription
            return .failure(err)
        }

        guard !airGapHardLock, !networkController.isHardLocked else {
            let err = MeshProtocolError.airGapHardLocked
            lastVaultSyncAck = nil
            lastVaultSyncError = err.localizedDescription
            meshStatusNote = "Air-Gap Hard Lock active — /api/mesh/vault/sync blocked."
            return .failure(err)
        }
        guard hasVerifiedQrPinnedSession,
              let pinnedSession = qrPinnedMeshSession,
              let rawEndpoint = pairedEndpoint?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawEndpoint.isEmpty,
              let client
        else {
            let err = MeshProtocolError.missingQrPinnedSession(
                "Refusing /api/mesh/vault/sync without an active verified QR-pinned session."
            )
            lastVaultSyncAck = nil
            lastVaultSyncError = err.localizedDescription
            meshStatusNote = err.localizedDescription
            return .failure(err)
        }
        if !sovereignTailnetOptIn && Self.isTailscaleEndpoint(rawEndpoint) {
            let err = MeshQrScanError.tailnetOptInRequired
            lastVaultSyncAck = nil
            lastVaultSyncError = err.localizedDescription
            meshStatusNote = err.localizedDescription
            return .failure(err)
        }
        let cleanBase = rawEndpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard cleanBase.caseInsensitiveCompare(pinnedSession.endpoint) == .orderedSame,
              let syncUrl = URL(string: "\(cleanBase)/api/mesh/vault/sync")
        else {
            let err = MeshProtocolError.invalidEndpoint(rawEndpoint)
            lastVaultSyncAck = nil
            lastVaultSyncError = err.localizedDescription
            return .failure(err)
        }

        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let deviceId = pairedDeviceId
        let exec = backgroundExecutor

        do {
            let signedReq = try await exec.run {
                try client.signMeshVaultSyncRequest(
                    endpoint: cleanBase,
                    deviceId: deviceId,
                    appId: appId,
                    artifactKind: artifactKind,
                    version: version,
                    encryptedSwmvBlob: encryptedSwmvBlob,
                    timestampMs: nowMs
                )
            }
            let bodyData = try JSONEncoder().encode(signedReq)
            let response = try await networkController.performMeshRequest(
                url: syncUrl,
                method: "POST",
                headers: [:],
                body: bodyData,
                purpose: "mesh_vault_sync",
                pinnedTlsCertSha256Hex: pinnedSession.pinnedTlsCertSha256Hex,
                recordOutcomeOnCompletion: true,
                timeoutInterval: 15.0,
                allowTailnet: sovereignTailnetOptIn
            )
            guard (200..<300).contains(response.statusCode) else {
                let detail = Self.extractWireErrorDetail(from: response.body)
                throw MeshProtocolError.httpStatusRejected(response.statusCode, detail: detail)
            }
            let ack = try JSONDecoder().decode(MeshVaultSyncAckEnvelope.self, from: response.body)
            try ack.verifyDesktopSignature(
                expectedDeviceId: deviceId,
                expectedAppId: signedReq.appId,
                expectedArtifactKind: signedReq.artifactKind,
                expectedVersion: version,
                expectedBlobSha256: signedReq.blobSha256,
                expectedStoredBytes: encryptedSwmvBlob.count,
                expectedDesktopPublicKeyHex: pinnedSession.desktopPubkeyHex
            )
            lastVaultSyncAck = ack
            lastVaultSyncError = nil
            meshStatusNote = "Synced encrypted \(ack.appId)/\(ack.artifactKind) v\(ack.version) (\(ack.storedBytes) B · LAN synced)."
            return .success(ack)
        } catch {
            lastVaultSyncAck = nil
            lastVaultSyncError = error.localizedDescription
            meshStatusNote = "Encrypted vault sync failed: \(error.localizedDescription)"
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
        handleEnrollmentOrSigningError(error, protectedStateChanged: false)
        SelfwareHaptics.milestoneGuardrail()
    }

    // MARK: - Actionable Recovery & Explicit Legacy `ios-sep-sovereign` Migration (`P1-4` & `P1-5`)

    private var activeEnrollmentCoordinator: SharedAppAttestEnrollmentCoordinator {
        (biometricSigner as? SecureEnclaveBiometricKeyManager)?.enrollmentCoordinator ?? .shared
    }

    /// Inspects Keychain and encrypted vault read-only for legacy `ios-sep-sovereign` or legacy Keychain-slot
    /// identities without mutating or deleting any keys (`P1-4`).
    @discardableResult
    public func inspectLegacyIdentityMigrationStatus() -> LegacyIdentityDetectionReport? {
        let coord = activeEnrollmentCoordinator
        let coreClient = client as? SelfwareCoreClient
        guard let report = try? coord.detectLegacyIdentity(
            coreClient: coreClient,
            targetDeviceId: pairedDeviceId
        ) else {
            pendingLegacyMigrationReport = nil
            return nil
        }
        pendingLegacyMigrationReport = report
        activeRecoveryGuidance = SubstrateRecoveryGuidance.fromError(
            SelfwareCoreError.legacyIdentityMigrationConsentRequired(report),
            protectedStateChanged: false,
            draftsPreserved: true,
            opGeneration: coord.enrollmentOpGeneration
        )
        return report
    }

    /// Maps enrollment repair, credential revocation, stale generation, and legacy migration consent errors
    /// into structured actionable recovery guidance without altering protected state (`P1-4` & `P1-5`).
    public func handleEnrollmentOrSigningError(
        _ error: Error,
        protectedStateChanged: Bool = false
    ) {
        let coord = activeEnrollmentCoordinator
        if let coreErr = error as? SelfwareCoreError {
            switch coreErr {
            case .legacyIdentityMigrationConsentRequired(let report):
                pendingLegacyMigrationReport = report
                activeRecoveryGuidance = SubstrateRecoveryGuidance.fromError(
                    coreErr,
                    protectedStateChanged: false,
                    draftsPreserved: true,
                    opGeneration: coord.enrollmentOpGeneration
                )
            case .credentialRevokedOrLocked, .enrollmentRepairRequired, .staleOperationGeneration:
                activeRecoveryGuidance = SubstrateRecoveryGuidance.fromError(
                    coreErr,
                    protectedStateChanged: protectedStateChanged,
                    draftsPreserved: true,
                    opGeneration: coord.enrollmentOpGeneration
                )
            default:
                break
            }
        }
    }

    /// Reconciles an interrupted or `enrollment_repair_required` App Attest WAL transaction from the recovery card (`P1-5`).
    @discardableResult
    public func repairEnrollmentFromRecoveryPanel() async -> Result<Void, Error> {
        guard !isRepairingEnrollment else {
            return .failure(SelfwareCoreError.backendError("Enrollment repair already in progress."))
        }
        isRepairingEnrollment = true
        defer { isRepairingEnrollment = false }
        let coord = activeEnrollmentCoordinator
        let coreClient = client as? SelfwareCoreClient
        do {
            try await coord.repairEnrollmentState(coreClient: coreClient)
            activeRecoveryGuidance = nil
            lastDecisionError = nil
            lastApprovalErrorBanner = nil
            meshStatusNote = "Hardware enrollment state reconciled cleanly (opGen #\(coord.enrollmentOpGeneration))."
            SelfwareHaptics.milestoneVerified()
            return .success(())
        } catch {
            handleEnrollmentOrSigningError(error, protectedStateChanged: false)
            meshStatusNote = "Enrollment repair blocked: \(error.localizedDescription)"
            SelfwareHaptics.milestoneGuardrail()
            return .failure(error)
        }
    }

    /// Executes explicit user-consented migration from a detected legacy `ios-sep-sovereign` or legacy Keychain-slot
    /// identity to canonical `ios-selfware-mobile` with full pre-migration WAL rollback protection (`P1-4`).
    @discardableResult
    public func confirmAndMigrateLegacyIdentity(
        preserveRollbackUntilVerified: Bool = true
    ) async -> Result<CanonicalAppAttestKeyRecord, Error> {
        guard !isMigratingLegacyIdentity else {
            return .failure(SelfwareCoreError.backendError("Legacy identity migration already in progress."))
        }
        guard let report = pendingLegacyMigrationReport ?? inspectLegacyIdentityMigrationStatus() else {
            return .failure(SelfwareCoreError.backendError("No legacy identity pending migration."))
        }
        isMigratingLegacyIdentity = true
        defer { isMigratingLegacyIdentity = false }

        let coord = activeEnrollmentCoordinator
        let coreClient = client as? SelfwareCoreClient
        let seManager = biometricSigner as? SecureEnclaveBiometricKeyManager
        let provider: any AppAttestProviding = seManager?.appAttestProvider ?? AppleDCAppAttestProvider()
        let trustedRoots = seManager?.trustedRootCertsDer ?? BiometricHardwareEnrollment.officialAppleAppAttestRootCertsDer
        let consent = LegacyIdentityMigrationConsent(
            legacyDeviceId: report.detectedLegacyDeviceId,
            targetDeviceId: report.targetDeviceId,
            confirmedAtMs: UInt64(Date().timeIntervalSince1970 * 1000),
            preserveRollbackUntilVerified: preserveRollbackUntilVerified
        )
        do {
            let outcome = try await coord.migrateLegacyIdentity(
                consent: consent,
                coreClient: coreClient,
                appAttestProvider: provider,
                trustedRootCertsDer: trustedRoots
            )
            pendingLegacyMigrationReport = nil
            activeRecoveryGuidance = nil
            lastDecisionError = nil
            lastApprovalErrorBanner = nil
            legacyMigrationStatusNote = "Migrated identity '\(report.detectedLegacyDeviceId)' -> '\(report.targetDeviceId)' atomically (opGen #\(coord.enrollmentOpGeneration))."
            meshStatusNote = legacyMigrationStatusNote
            SelfwareHaptics.milestoneVerified()
            return .success(outcome.record)
        } catch {
            handleEnrollmentOrSigningError(error, protectedStateChanged: false)
            legacyMigrationStatusNote = "Migration did not complete (prior legacy identity preserved): \(error.localizedDescription)"
            meshStatusNote = legacyMigrationStatusNote
            SelfwareHaptics.milestoneGuardrail()
            return .failure(error)
        }
    }

    /// Clears a latched credential-revocation lock ONLY after explicit 2-step UI confirmation (`P0-2` & `P1-5`),
    /// always retiring/clearing the revoked canonical record + encrypted vault files so re-enrollment mints a fresh key.
    @discardableResult
    public func resetLockedCredentialAfterTwoStepConfirmation(
        userConfirmed: Bool
    ) async -> Result<Void, Error> {
        let coord = activeEnrollmentCoordinator
        let coreClient = client as? SelfwareCoreClient
        do {
            try await coord.resetRevokedCredentialLatchAfterConfirmation(
                userConfirmedReset: userConfirmed,
                coreClient: coreClient,
                clearStoredCanonicalRecord: true
            )
            activeRecoveryGuidance = nil
            lastDecisionError = nil
            lastApprovalErrorBanner = nil
            meshStatusNote = "Locked credential retired and reset after 2-step confirmation (opGen #\(coord.enrollmentOpGeneration)); ready for fresh hardware enrollment."
            SelfwareHaptics.milestoneVerified()
            return .success(())
        } catch {
            handleEnrollmentOrSigningError(error, protectedStateChanged: false)
            SelfwareHaptics.milestoneGuardrail()
            return .failure(error)
        }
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
    public let onSyncEncryptedVaultDelta: (() async -> Result<MeshVaultSyncAckEnvelope, Error>)?
    public let onUnpairDesktopMesh: (() -> Void)?

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @State private var expandedCardIds: Set<String> = ["pdvr-2"]
    @State private var showFrostTimeline: Bool = false

    public init(
        store: ControlPlaneStore,
        airGapHardLock: Bool,
        isEmbeddedInSheet: Bool = false,
        onSubmitApprovalDecision: ((MobilePendingApproval, String, String?) async -> Result<MeshDecideAckEnvelope, Error>)? = nil,
        onSyncEncryptedVaultDelta: (() async -> Result<MeshVaultSyncAckEnvelope, Error>)? = nil,
        onUnpairDesktopMesh: (() -> Void)? = nil
    ) {
        self.store = store
        self.airGapHardLock = airGapHardLock
        self.isEmbeddedInSheet = isEmbeddedInSheet
        self.onSubmitApprovalDecision = onSubmitApprovalDecision
        self.onSyncEncryptedVaultDelta = onSyncEncryptedVaultDelta
        self.onUnpairDesktopMesh = onUnpairDesktopMesh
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
            ApprovalDiffBottomSheet(
                approval: approval,
                isPreviewMode: store.isPreviewMode || approval.isLocalPreview,
                isSubmitting: store.isSubmittingDecision || store.submissionState(for: approval.approvalId) == .submitting,
                submissionState: store.submissionState(for: approval.approvalId),
                errorMessage: approval.isLocalPreview ? nil : store.displayedDecisionError,
                onDecide: { decision, note in
                    if store.isPreviewMode || approval.isLocalPreview {
                        _ = store.recordPreviewSandboxDecision(
                            for: approval,
                            decision: decision,
                            modifyNote: note
                        )
                    } else if store.hasMutualHmacPairedSession && store.showsSegregatedPreviewSandboxSection {
                        Task { @MainActor in
                            _ = await store.submitLiveApprovalDecision(
                                for: approval,
                                decision: decision,
                                modifyNote: note,
                                airGapHardLock: airGapHardLock
                            )
                        }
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
                if let guidance = store.activeRecoveryGuidance {
                    SubstrateRecoveryGuidanceCard(
                        guidance: guidance,
                        isBusy: store.isRepairingEnrollment || store.isMigratingLegacyIdentity,
                        onAction: { action in
                            switch action {
                            case .restorePrevious, .retry:
                                Task { @MainActor in
                                    _ = await store.repairEnrollmentFromRecoveryPanel()
                                }
                            case .resume:
                                if store.pendingLegacyMigrationReport != nil {
                                    Task { @MainActor in
                                        _ = await store.confirmAndMigrateLegacyIdentity()
                                    }
                                } else {
                                    Task { @MainActor in
                                        _ = await store.repairEnrollmentFromRecoveryPanel()
                                    }
                                }
                            case .inspectDiagnostics, .resetAfterConfirmation:
                                break
                            }
                        },
                        onConfirmedReset: {
                            Task { @MainActor in
                                _ = await store.resetLockedCredentialAfterTwoStepConfirmation(userConfirmed: true)
                            }
                        }
                    )
                }
                if let legacyReport = store.pendingLegacyMigrationReport {
                    legacyIdentityMigrationCard(report: legacyReport)
                }
                executionHeaderCard
                bigBrainMeshHubCard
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

    // MARK: - Explicit Legacy Identity Migration Consent Card (`P1-4` & `P1-5`)

    private func legacyIdentityMigrationCard(report: LegacyIdentityDetectionReport) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 8) {
                Label("LEGACY IDENTITY DETECTED", systemImage: "arrow.triangle.2.circlepath.circle.fill")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.statusPartialInk)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 5)
                    .background(SelfwarePalette.statusPartial.opacity(0.14))
                    .clipShape(Capsule())
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("sw.control.legacyMigrationBadge")
                Spacer(minLength: 4)
                HonestStatusBadge("NO SILENT MUTATION", level: .verified)
            }

            Text("Explicit Migration Consent Required")
                .font(.headline)
                .foregroundStyle(SelfwarePalette.textPrimary)

            Text(report.plainLanguageStatus)
                .font(.callout)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            VStack(alignment: .leading, spacing: 4) {
                Text("Source ID: \(report.detectedLegacyDeviceId) -> Target ID: \(report.targetDeviceId)")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                Text("Existing Key Fingerprint: \(report.existingKeyFingerprint.prefix(24))…")
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.textMuted)
                Text("Provenance: \(report.attestationProvenance)")
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.textMuted)
                if let slot = report.legacyKeychainSlotOrigin {
                    Text("Legacy Keychain Slot: \(slot.rawValue)")
                        .font(.caption2.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                }
            }
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(SelfwarePalette.panelAlt)
            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))

            HStack(spacing: 8) {
                Label("ROLLBACK SNAPSHOT PRESERVED", systemImage: "checkmark.shield.fill")
                    .font(.caption2.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.statusVerifiedInk)
                Spacer()
                Label("ZERO DOWNGRADE", systemImage: "lock.shield.fill")
                    .font(.caption2.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
            }

            Button {
                SelfwareHaptics.tap()
                Task { @MainActor in
                    _ = await store.confirmAndMigrateLegacyIdentity(preserveRollbackUntilVerified: true)
                }
            } label: {
                Label(
                    store.isMigratingLegacyIdentity
                        ? "Migrating Identity…"
                        : "Approve & Migrate to \(report.targetDeviceId)",
                    systemImage: "checkmark.seal.fill"
                )
                .font(.callout.weight(.semibold))
                .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
            }
            .buttonStyle(.bordered)
            .tint(SelfwarePalette.chromeAccentInk)
            .disabled(store.isMigratingLegacyIdentity)
            .accessibilityLabel("Approve and migrate legacy identity \(report.detectedLegacyDeviceId) to \(report.targetDeviceId)")
            .accessibilityHint("Persists a rollback snapshot before migrating and restores your previous identity if interrupted.")
            .accessibilityIdentifier("sw.control.confirmLegacyMigrationButton")

            if let note = store.legacyMigrationStatusNote {
                Text(note)
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .selfwareCard(
            background: SelfwarePalette.panel,
            borderColor: SelfwarePalette.statusPartial,
            lineWidth: 1.3
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sw.control.legacyMigrationCard")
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
                    HonestStatusBadge(
                        store.isPairedOverLan ? "LAN PAIRED · PINNED" : (airGapHardLock ? "AIR-GAP LOCKED" : "UNPAIRED"),
                        level: store.isPairedOverLan ? .verified : .partial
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

    // MARK: - Interactive Big-Brain Mesh Hub Controls (Health, Offload, Vault Sync & Opt-In Tailnet)

    private var bigBrainMeshHubCard: some View {
        let healthBadgeLabel: String = {
            if store.isPreviewMode { return "PREVIEW · OFFLINE" }
            if airGapHardLock { return "AIR-GAP LOCKED" }
            if store.isPairedEndpointBlockedByStrictLanPolicy { return "TAILNET BLOCKED" }
            if let healthy = store.lastMeshHealth {
                return "HEALTHY · \(healthy.hubId.prefix(12))"
            }
            if store.lastMeshHealthError != nil { return "HEALTH FAILED" }
            return store.isPairedOverLan ? "UNCHECKED" : "UNPAIRED"
        }()
        let healthBadgeLevel: HonestStatusBadge.Level = {
            if store.isPreviewMode { return .partial }
            if airGapHardLock || store.isPairedEndpointBlockedByStrictLanPolicy || store.lastMeshHealthError != nil {
                return .blocked
            }
            if store.lastMeshHealth != nil { return .verified }
            return .partial
        }()
        let meshActionSummary: String = {
            if store.isPreviewMode {
                return "Preview mode isolates live mesh endpoints (sandbox · OS egress unmeasured)."
            }
            if let offload = store.lastMeshOffloadOutcome {
                if offload.servedByDesktop, let resp = offload.desktopResponse {
                    return "Offload: \(resp.model) (\(resp.privacyTier) · LAN local)"
                }
                let reason = offload.fallbackReason?.rawValue ?? "blocked"
                let detail = offload.fallbackDetail ?? "desktop offload unavailable"
                if offload.fallbackToLocalFg270m {
                    return "Offload fallback -> FG-270M (\(reason)): \(detail)"
                }
                return "Offload blocked (\(reason)): \(detail) (no local GGUF loaded)"
            }
            if let syncAck = store.lastVaultSyncAck {
                return "Vault Sync: \(syncAck.appId)/\(syncAck.artifactKind) v\(syncAck.version) (\(syncAck.storedBytes) B · LAN synced)"
            }
            if let syncErr = store.lastVaultSyncError {
                return "Vault Sync blocked: \(syncErr)"
            }
            if let healthErr = store.lastMeshHealthError {
                return "Health blocked: \(healthErr)"
            }
            if let health = store.lastMeshHealth {
                return "Hub \(health.hubId) TLS-pinned & Ed25519 verified (LAN peer)."
            }
            return store.isPairedOverLan
                ? "Paired endpoint ready — tap Check Health, Test Offload, or Sync Vault."
                : "Pair a desktop node via Models -> Scan Pair QR to enable live Big-Brain routes."
        }()

        return VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 8) {
                Text("BIG-BRAIN MESH HUB")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge(healthBadgeLabel, level: healthBadgeLevel)
                    .accessibilityIdentifier("sw.control.meshHealthBadge")
            }

            Toggle(
                isOn: Binding(
                    get: { store.sovereignTailnetOptIn },
                    set: { enabled in
                        SelfwareHaptics.selection()
                        store.sovereignTailnetOptIn = enabled
                    }
                )
            ) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Sovereign Tailnet Opt-In")
                        .font(SelfwareTypography.body.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text(
                        store.sovereignTailnetOptIn
                            ? "Permits 100.64.0.0/10 & *.ts.net over pinned TLS (IMDS & WAN remain hard-blocked)."
                            : "Strict LAN Only (RFC-1918 + loopback, Lean 4 LM1 default; Tailscale blocked)."
                    )
                    .font(SelfwareTypography.bodySecondary)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                }
            }
            .frame(minHeight: SelfwareMetrics.minTouchTarget)
            .tint(SelfwarePalette.chromeAccent)
            .accessibilityIdentifier("sw.control.tailnetOptInToggle")

            HStack(spacing: 8) {
                Button {
                    SelfwareHaptics.tap()
                    Task { @MainActor in
                        _ = await store.checkDesktopMeshHealth(airGapHardLock: airGapHardLock)
                    }
                } label: {
                    Text(store.isCheckingMeshHealth ? "Checking…" : "Check Health")
                        .font(SelfwareTypography.bodySecondary.weight(.semibold))
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                }
                .buttonStyle(.bordered)
                .tint(SelfwarePalette.textPrimary)
                .disabled(store.isPreviewMode || store.isCheckingMeshHealth)
                .accessibilityIdentifier("sw.control.meshHealthButton")

                Button {
                    SelfwareHaptics.tap()
                    Task { @MainActor in
                        _ = await store.offloadToDesktopMesh(
                            prompt: "Return concise readiness status for sovereign coding offload.",
                            systemPrompt: "Respond with one concise line.",
                            maxTokens: 64,
                            temperature: 0.0,
                            timeoutSeconds: 8.0,
                            airGapHardLock: airGapHardLock,
                            localFg270mFallback: nil
                        )
                    }
                } label: {
                    Text(store.isRunningMeshOffload ? "Offloading…" : "Test Offload")
                        .font(SelfwareTypography.bodySecondary.weight(.semibold))
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                }
                .buttonStyle(.bordered)
                .tint(SelfwarePalette.chromeAccentInk)
                .disabled(store.isPreviewMode || store.isRunningMeshOffload)
                .accessibilityIdentifier("sw.control.meshOffloadButton")

                Button {
                    SelfwareHaptics.tap()
                    Task { @MainActor in
                        if let onSyncEncryptedVaultDelta {
                            _ = await onSyncEncryptedVaultDelta()
                        } else {
                            store.lastVaultSyncAck = nil
                            store.lastVaultSyncError =
                                "Vault sync unavailable: no sealed SWMV encrypted vault snapshot configured (placeholder ciphertext disabled)."
                            store.meshStatusNote = store.lastVaultSyncError
                        }
                    }
                } label: {
                    Text(store.isSyncingVaultDelta ? "Syncing…" : "Sync Vault")
                        .font(SelfwareTypography.bodySecondary.weight(.semibold))
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                }
                .buttonStyle(.bordered)
                .tint(SelfwarePalette.textPrimary)
                .disabled(store.isPreviewMode || store.isSyncingVaultDelta)
                .accessibilityIdentifier("sw.control.meshVaultSyncButton")
            }

            if store.isPairedOverLan || store.pairedEndpoint != nil {
                Button {
                    SelfwareHaptics.tap()
                    store.clearPairedSession()
                    onUnpairDesktopMesh?()
                } label: {
                    Text("Unpair Desktop Mesh Session")
                        .font(SelfwareTypography.bodySecondary.weight(.semibold))
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                }
                .buttonStyle(.bordered)
                .tint(SelfwarePalette.stateGuardrail)
                .disabled(store.isPreviewMode)
                .accessibilityIdentifier("sw.control.meshUnpairButton")
            }

            Text(meshActionSummary)
                .font(SelfwareTypography.monoCode)
                .foregroundStyle(
                    store.lastMeshHealth != nil || store.lastVaultSyncAck != nil || (store.lastMeshOffloadOutcome?.servedByDesktop == true)
                        ? SelfwarePalette.stateVerified
                        : SelfwarePalette.textSecondary
                )
                .accessibilityIdentifier("sw.control.meshActionStatus")
        }
        .selfwareCard()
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
                                } else {
                                    HonestStatusBadge(
                                        subState.rawValue,
                                        level: subState == .signingBlocked || subState == .serverRejected ? .blocked : .partial
                                    )
                                }
                            }
                            Text(approval.summary)
                                .font(SelfwareTypography.body.weight(.medium))
                                .foregroundStyle(SelfwarePalette.textPrimary)
                                .multilineTextAlignment(.leading)
                            HStack {
                                Text(store.isPreviewMode || approval.isLocalPreview ? "Review diff & decide" : "Hardware-sign & submit decision")
                                    .font(SelfwareTypography.monoBadge)
                                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                                Spacer()
                                Image(systemName: store.isPreviewMode || approval.isLocalPreview ? "chevron.up.circle.fill" : "lock.shield.fill")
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
                    .accessibilityElement(children: .contain)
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
    public let errorMessage: String?
    public let onDecide: (_ decision: String, _ modifyNote: String?) -> Void

    @State private var showModifyField: Bool = false
    @State private var modifyNote: String = ""

    public init(
        approval: MobilePendingApproval,
        isPreviewMode: Bool = false,
        isSubmitting: Bool = false,
        submissionState: ApprovalSubmissionState = .pending,
        errorMessage: String? = nil,
        errorBanner: String? = nil,
        onDecide: @escaping (_ decision: String, _ modifyNote: String?) -> Void
    ) {
        self.approval = approval
        self.isPreviewMode = isPreviewMode || approval.isLocalPreview
        self.isSubmitting = isSubmitting || submissionState == .submitting
        self.submissionState = submissionState
        self.errorMessage = errorMessage ?? errorBanner
        self.onDecide = onDecide
    }

    public var body: some View {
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
                        } else if submissionState == .signingBlocked || submissionState == .serverRejected {
                            HonestStatusBadge(submissionState.rawValue, level: .blocked)
                        } else {
                            HonestStatusBadge("SE P-256 REQUIRED", level: .info)
                        }
                    }

                    Text(approval.summary)
                        .font(SelfwareTypography.cardTitle)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .accessibilityAddTraits(.isHeader)
                        .accessibilityLabel("Approval summary: \(approval.summary)")
                        .accessibilityValue("Tool \(approval.toolName), risk \(approval.riskLabel), status \(submissionState.rawValue)")

                    Text("sha256: \(approval.payloadSha256.prefix(24))…")
                        .font(SelfwareTypography.monoCode)
                        .foregroundStyle(SelfwarePalette.textMuted)

                    if !approval.biometricChallengeNonce.isEmpty {
                        Text("challenge: \(approval.biometricChallengeNonce.prefix(24))")
                            .font(SelfwareTypography.monoCode)
                            .foregroundStyle(SelfwarePalette.textMuted)
                    }

                    if let errorMessage, !errorMessage.isEmpty {
                        Text(errorMessage)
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
                        .background(SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10)
                                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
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

            // Sticky thumb-zone permission gate bar (44pt+ targets; safe-default Reject is prominent, Approve is secondary bordered)
            HStack(spacing: 10) {
                Button {
                    onDecide("deny", nil)
                } label: {
                    Text("Reject")
                        .font(SelfwareTypography.body.weight(.semibold))
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                }
                .buttonStyle(.borderedProminent)
                .tint(SelfwarePalette.stateGuardrail)
                .disabled(isSubmitting)
                .accessibilityLabel("Reject \(approval.toolName) approval")
                .accessibilityValue(submissionState.rawValue)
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
                .accessibilityLabel(showModifyField ? "Send constraint note for \(approval.toolName)" : "Add constraint note for \(approval.toolName)")
                .accessibilityIdentifier("sw.approvalSheet.modify")

                Button {
                    onDecide("once", nil)
                } label: {
                    if isSubmitting {
                        ProgressView()
                            .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                    } else {
                        Text("Approve")
                            .font(SelfwareTypography.body.weight(.semibold))
                            .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                    }
                }
                .buttonStyle(.bordered)
                .tint(SelfwarePalette.stateVerified)
                .disabled(isSubmitting)
                .accessibilityLabel("Approve \(approval.toolName) once with Secure Enclave biometric verification")
                .accessibilityValue(isSubmitting ? "Submitting biometric approval" : submissionState.rawValue)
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
            fg = SelfwarePalette.textSecondary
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
    public let onSyncEncryptedVaultDelta: (() async -> Result<MeshVaultSyncAckEnvelope, Error>)?
    public let onUnpairDesktopMesh: (() -> Void)?
    public let onClose: (() -> Void)?

    public init(
        store: ControlPlaneStore,
        airGapHardLock: Bool,
        onSyncEncryptedVaultDelta: (() async -> Result<MeshVaultSyncAckEnvelope, Error>)? = nil,
        onUnpairDesktopMesh: (() -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self.store = store
        self.airGapHardLock = airGapHardLock
        self.onSyncEncryptedVaultDelta = onSyncEncryptedVaultDelta
        self.onUnpairDesktopMesh = onUnpairDesktopMesh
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
                isEmbeddedInSheet: true,
                onSyncEncryptedVaultDelta: onSyncEncryptedVaultDelta,
                onUnpairDesktopMesh: onUnpairDesktopMesh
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
