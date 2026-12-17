import CSelfwareMobileABI
import Foundation
import Security
#if canImport(UIKit)
import UIKit
#endif

// MARK: - Sacred-Space Social Airlock Models (Rust C-ABI 1:1)

public enum SocialChannelModel: String, Codable, Sendable, CaseIterable {
    case xApiV2ReadOnly = "x_api_v2_read_only"
    case localRssBridge = "local_rss_bridge"
    case rssAtomFeed = "rss_atom_feed"
    case blueskyPublicReadOnly = "bluesky_public_read_only"
    case nostrReadOnly = "nostr_read_only"
    case shareSheetOnly = "share_sheet_only"
}

public struct OutboundShareRequestModel: Codable, Equatable, Sendable {
    public let text: String
    public let target_channel: SocialChannelModel
    public let redact_wallet_addresses: Bool
    public let acknowledge_phi_items: [String]
    public let image_bytes_base64: String?
    public let include_x_deeplink: Bool

    public init(
        text: String,
        targetChannel: SocialChannelModel = .shareSheetOnly,
        redactWalletAddresses: Bool = true,
        acknowledgePhiItems: [String] = [],
        imageBytesBase64: String? = nil,
        includeXDeeplink: Bool = false
    ) {
        self.text = text
        self.target_channel = targetChannel
        self.redact_wallet_addresses = redactWalletAddresses
        self.acknowledge_phi_items = acknowledgePhiItems
        self.image_bytes_base64 = imageBytesBase64
        self.include_x_deeplink = includeXDeeplink
    }
}

public struct OutboundShareFindingModel: Codable, Equatable, Sendable {
    public let kind: String
    public let severity: String
    public let code: String
    public let detail: String
    public let redacted_preview: String
}

public struct OutboundShareReceiptModel: Codable, Equatable, Sendable {
    public let allowed: Bool
    public let blocked_reasons: [String]
    public let sanitized_text: String
    public let x_handoff_uri: String?
    public let findings: [OutboundShareFindingModel]
    public let stripped_metadata_chunks: Int
    public let scrubbed_image_base64: String?
    public let scrubbed_image_bytes_len: Int?
    public let cloud_bytes_sent: UInt64
    public let airgap_verified: Bool
}

public struct SocialReadOnlyGrantRequest: Codable, Equatable, Sendable {
    public let grant_id: String
    public let channel: SocialChannelModel
    public let allowed_sources: [String]
    public let max_pulls_per_day: UInt8
    public let max_items_per_pull: UInt16
    public let max_response_bytes: Int
    public let issued_epoch_secs: UInt64?
    public let ttl_secs: UInt64
    public let user_confirmed: Bool
    public let clear_on_background: Bool
    public let byo_bearer_token: String?

    public init(
        grantId: String,
        channel: SocialChannelModel,
        allowedSources: [String],
        maxPullsPerDay: UInt8 = 4,
        maxItemsPerPull: UInt16 = 40,
        maxResponseBytes: Int = 262_144,
        issuedEpochSecs: UInt64? = nil,
        ttlSecs: UInt64 = 86_400,
        userConfirmed: Bool = true,
        clearOnBackground: Bool = true,
        byoBearerToken: String? = nil
    ) {
        self.grant_id = grantId
        self.channel = channel
        self.allowed_sources = allowedSources
        self.max_pulls_per_day = maxPullsPerDay
        self.max_items_per_pull = maxItemsPerPull
        self.max_response_bytes = maxResponseBytes
        self.issued_epoch_secs = issuedEpochSecs
        self.ttl_secs = ttlSecs
        self.user_confirmed = userConfirmed
        self.clear_on_background = clearOnBackground
        self.byo_bearer_token = byoBearerToken
    }
}

public struct AuthorizedSocialFetchModel: Codable, Equatable, Sendable {
    public let grant_id: String
    public let channel: SocialChannelModel
    public let method: String
    public let url: String
    public let endpoint_tier: String
    public let egress_purpose: String
    public let allow_redirects: Bool
    public let allow_cookies: Bool
    public let max_response_bytes: Int
    public let max_items_per_pull: UInt16
    public let requires_byo_bearer_header: Bool
    public let static_headers: [String: String]
    public let pulls_remaining_today: UInt8
}

public struct CalmDigestCardModel: Codable, Equatable, Sendable {
    public let source: String
    public let summary: String
    public let source_url: String?
}

public struct CalmDigestCardSetModel: Codable, Equatable, Sendable {
    public let channel: SocialChannelModel
    public let cards: [CalmDigestCardModel]
    public let filtered_noise_count: Int
    public let closing_line: String
}

public struct CalmDigestPromptEnvelopeModel: Codable, Equatable, Sendable {
    public let channel: SocialChannelModel
    public let tools: [String]
    public let tool_choice: String
    public let trust_level: String
    public let system_prompt: String
    public let user_prompt: String
    public let stripped_injection_artifacts: Int
    public let deterministic_fallback_digest: CalmDigestCardSetModel
    public let vault_airlock_isolated: Bool
}

public struct SocialPanicWipeReceiptModel: Codable, Equatable, Sendable {
    public let ok: Bool
    public let revoked_grants: Int
    public let zeroized_tokens: Int
    public let wiped_quarantine_items: Int
    public let remaining_grants: Int
    public let remaining_tokens: Int
    public let quarantine_items_remaining: Int
    public let ram_zeroized: Bool
    public let cloud_bytes_sent: UInt64
}

private struct SocialPrepareShareEnvelope: Decodable {
    let ok: Bool
    let receipt: OutboundShareReceiptModel
}

private struct SocialAuthorizeFetchEnvelope: Decodable {
    let ok: Bool
    let fetch: AuthorizedSocialFetchModel
}

private struct SocialDigestEnvelope: Decodable {
    let ok: Bool
    let digest_prompt: CalmDigestPromptEnvelopeModel
}

private struct SocialPanicWipeEnvelope: Decodable {
    let ok: Bool
    let receipt: SocialPanicWipeReceiptModel
}

// MARK: - SelfwareSubstrateClient Social Airlock FFI Extensions

public extension SelfwareSubstrateClient {
    /// Tier 1 (`0 B` egress): Scrub outbound text and optional JPEG/PNG attachment before OS Share Sheet handoff.
    func prepareOutboundShare(_ request: OutboundShareRequestModel) throws -> OutboundShareReceiptModel {
        let encoded = try JSONEncoder().encode(request)
        guard let payloadJson = String(data: encoded, encoding: .utf8) else {
            throw SelfwareCoreError.backendError("Unable to encode OutboundShareRequestModel as UTF-8")
        }
        let raw = try invokeStringOperation("sw_mobile_social_prepare_share_json") { h in
            payloadJson.withCString { cPayload in
                sw_mobile_social_prepare_share_json(h, cPayload)
            }
        }
        try checkFfiError(raw)
        return try decode(SocialPrepareShareEnvelope.self, from: raw, operation: "sw_mobile_social_prepare_share_json").receipt
    }

    /// Tier 1 (`0 B` egress): Strip EXIF/GPS/XMP/IPTC/COM & PNG text metadata in pure Rust.
    static func stripImageMetadata(_ imageData: Data) throws -> (data: Data, strippedChunks: Int) {
        guard !imageData.isEmpty else {
            throw SelfwareCoreError.backendError("Image payload must not be empty")
        }
        var outPtr: UnsafeMutablePointer<UInt8>?
        var outLen: Int = 0
        let strippedCount: Int32 = imageData.withUnsafeBytes { rawBuf in
            guard let base = rawBuf.bindMemory(to: UInt8.self).baseAddress else { return -1 }
            return sw_mobile_social_strip_image_metadata(base, imageData.count, &outPtr, &outLen)
        }
        guard strippedCount >= 0, let ptr = outPtr, outLen > 0 else {
            throw SelfwareCoreError.backendError("Image metadata scrubber rejected payload (code \(strippedCount))")
        }
        defer { sw_mobile_free_bytes(ptr, outLen) }
        return (Data(bytes: ptr, count: outLen), Int(strippedCount))
    }

    /// Tier 2: Register an explicit opt-in bounded read-only social grant in RAM.
    func registerSocialReadOnlyGrant(_ grant: SocialReadOnlyGrantRequest) throws -> String {
        let encoded = try JSONEncoder().encode(grant)
        guard let grantJson = String(data: encoded, encoding: .utf8) else {
            throw SelfwareCoreError.backendError("Unable to encode SocialReadOnlyGrantRequest")
        }
        let raw = try invokeStringOperation("sw_mobile_social_grant_readonly_json") { h in
            grantJson.withCString { cGrant in
                sw_mobile_social_grant_readonly_json(h, cGrant)
            }
        }
        try checkFfiError(raw)
        return raw
    }

    /// Tier 2: Validate a strict `GET`-only social fetch before executing ephemeral HTTP transport.
    func authorizeSocialFetch(
        grantId: String,
        method: String = "GET",
        url: String,
        nowEpochSecs: UInt64? = nil
    ) throws -> AuthorizedSocialFetchModel {
        var dict: [String: Any] = [
            "grant_id": grantId,
            "method": method,
            "url": url,
        ]
        if let now = nowEpochSecs {
            dict["now_epoch_secs"] = now
        }
        let data = try JSONSerialization.data(withJSONObject: dict)
        guard let reqJson = String(data: data, encoding: .utf8) else {
            throw SelfwareCoreError.backendError("Unable to encode social fetch request JSON")
        }
        let raw = try invokeStringOperation("sw_mobile_social_authorize_fetch_json") { h in
            reqJson.withCString { cReq in
                sw_mobile_social_authorize_fetch_json(h, cReq)
            }
        }
        try checkFfiError(raw)
        return try decode(SocialAuthorizeFetchEnvelope.self, from: raw, operation: "sw_mobile_social_authorize_fetch_json").fetch
    }

    /// Tier 2: Ingest untrusted feed bytes into RAM quarantine and build a `tools = []` calm-digest prompt.
    func ingestSocialFeedAndBuildDigestPrompt(
        channel: SocialChannelModel,
        rawBody: String
    ) throws -> CalmDigestPromptEnvelopeModel {
        let raw = try invokeStringOperation("sw_mobile_social_ingest_and_build_digest_prompt_json") { h in
            channel.rawValue.withCString { cChan in
                rawBody.withCString { cBody in
                    sw_mobile_social_ingest_and_build_digest_prompt_json(h, cChan, cBody)
                }
            }
        }
        try checkFfiError(raw)
        return try decode(
            SocialDigestEnvelope.self,
            from: raw,
            operation: "sw_mobile_social_ingest_and_build_digest_prompt_json"
        ).digest_prompt
    }

    /// Instant Panic Kill-Switch & Shred for the Social Airlock (zeroes RAM tokens, revokes grants, wipes quarantine).
    func panicWipeSocialAirlock() throws -> SocialPanicWipeReceiptModel {
        let raw = try invokeStringOperation("sw_mobile_social_panic_wipe") { h in
            sw_mobile_social_panic_wipe(h)
        }
        try checkFfiError(raw)
        return try decode(SocialPanicWipeEnvelope.self, from: raw, operation: "sw_mobile_social_panic_wipe").receipt
    }
}

// MARK: - Keychain Slot for Optional BYO Read-Only Bearer Token (Zero iCloud Sync)

public final class SocialAirlockKeychainTokenStore: Sendable {
    public static let defaultService = "design.selfware.substrate.social"
    public static let defaultAccount = "byo-readonly-bearer-v1"

    private let service: String
    private let account: String

    public init(service: String = defaultService, account: String = defaultAccount) {
        self.service = service
        self.account = account
    }

    public func storeBearerToken(_ token: String) throws {
        guard let data = token.data(using: .utf8), !data.isEmpty else {
            throw SelfwareCoreError.backendError("BYO Bearer token must not be empty")
        }
        _ = deleteAllTokens()
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecValueData as String: data,
            kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
        ]
        let status = SecItemAdd(query as CFDictionary, nil)
        guard status == errSecSuccess else {
            throw SelfwareCoreError.keychainFailure(status)
        }
    }

    public func loadBearerToken() -> String? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            kSecReturnData as String: kCFBooleanTrue as Any,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        guard status == errSecSuccess, let data = item as? Data else {
            return nil
        }
        return String(data: data, encoding: .utf8)
    }

    @discardableResult
    public func deleteAllTokens() -> Bool {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
        ]
        let status = SecItemDelete(query as CFDictionary)
        return status == errSecSuccess || status == errSecItemNotFound
    }
}

// MARK: - Ephemeral, Cookie-Free, Redirect-Blocking Social Airlock Bridge

private final class NoRedirectSessionDelegate: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    private let policyController: AirGapPolicyController
    private let lock = NSLock()
    private var measuredRemoteIpByTaskId: [Int: String] = [:]
    private var peerViolationByTaskId: [Int: Error] = [:]

    init(policyController: AirGapPolicyController) {
        self.policyController = policyController
        super.init()
    }

    func consumeTaskTelemetry(taskIdentifier: Int) -> (remoteIp: String?, violation: Error?) {
        lock.lock()
        defer { lock.unlock() }
        let ip = measuredRemoteIpByTaskId.removeValue(forKey: taskIdentifier)
        let err = peerViolationByTaskId.removeValue(forKey: taskIdentifier)
        return (ip, err)
    }

    func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        didReceive challenge: URLAuthenticationChallenge,
        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
        if policyController.airGapHardLocked {
            completionHandler(.cancelAuthenticationChallenge, nil)
            return
        }
        guard challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust,
              let serverTrust = challenge.protectionSpace.serverTrust
        else {
            completionHandler(.performDefaultHandling, nil)
            return
        }
        let expectedHost = (task.originalRequest?.url?.host ?? challenge.protectionSpace.host)
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        guard !expectedHost.isEmpty else {
            completionHandler(.cancelAuthenticationChallenge, nil)
            return
        }
        let sslPolicy = SecPolicyCreateSSL(true, expectedHost as CFString)
        SecTrustSetPolicies(serverTrust, sslPolicy)
        var trustErr: CFError?
        if SecTrustEvaluateWithError(serverTrust, &trustErr) {
            completionHandler(.useCredential, URLCredential(trust: serverTrust))
        } else {
            completionHandler(.cancelAuthenticationChallenge, nil)
        }
    }

    func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        didFinishCollecting metrics: URLSessionTaskMetrics
    ) {
        for tx in metrics.transactionMetrics where tx.resourceFetchType == .networkLoad {
            guard let rawIp = tx.remoteAddress?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !rawIp.isEmpty
            else {
                continue
            }
            if let canonical = AirGapNetworkController.canonicalizeIpAddress(rawIp) {
                // Reject link-local cloud IMDS endpoints on all social airlock pulls
                if canonical == "169.254.169.254" || canonical == "100.100.100.200" || canonical == "fd00:ec2::254" {
                    lock.lock()
                    peerViolationByTaskId[task.taskIdentifier] = AirGapNetworkError.disallowedResolvedIp(
                        host: tx.request.url?.host ?? "social",
                        ip: canonical
                    )
                    lock.unlock()
                } else {
                    lock.lock()
                    measuredRemoteIpByTaskId[task.taskIdentifier] = canonical
                    lock.unlock()
                }
            }
        }
    }

    func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest,
        completionHandler: @escaping (URLRequest?) -> Void
    ) {
        // Sacred-Space Airlock invariant: NEVER follow cross-host or arbitrary redirects.
        completionHandler(nil)
    }
}

public final class SocialAirlockBridge: @unchecked Sendable {
    private let tokenStore: SocialAirlockKeychainTokenStore
    private let policyController: AirGapPolicyController
    private let sessionLock = NSLock()
    private let delegate: NoRedirectSessionDelegate
    private var sessionOwnerKey: String
    private var ephemeralSession: URLSession

    public init(
        tokenStore: SocialAirlockKeychainTokenStore = SocialAirlockKeychainTokenStore(),
        policyController: AirGapPolicyController = .shared,
        configuration: URLSessionConfiguration? = nil
    ) {
        self.tokenStore = tokenStore
        self.policyController = policyController
        let sessionDelegate = NoRedirectSessionDelegate(policyController: policyController)
        self.delegate = sessionDelegate
        let ownerKey = "SocialAirlockBridge.\(UUID().uuidString)"
        self.sessionOwnerKey = ownerKey
        let session = Self.makeHardenedEphemeralSession(delegate: sessionDelegate, configuration: configuration)
        self.ephemeralSession = session
        policyController.registerSession(session, ownerKey: ownerKey)
    }

    deinit {
        policyController.unregisterSession(ownerKey: sessionOwnerKey)
        ephemeralSession.invalidateAndCancel()
    }

    private static func makeHardenedEphemeralSession(
        delegate: URLSessionTaskDelegate,
        configuration: URLSessionConfiguration? = nil
    ) -> URLSession {
        let config = (configuration?.copy() as? URLSessionConfiguration) ?? URLSessionConfiguration.ephemeral
        config.httpShouldSetCookies = false
        config.httpCookieAcceptPolicy = .never
        config.httpCookieStorage = nil
        config.urlCache = nil
        config.requestCachePolicy = .reloadIgnoringLocalAndRemoteCacheData
        config.timeoutIntervalForRequest = 12
        config.timeoutIntervalForResource = 20
        return URLSession(configuration: config, delegate: delegate, delegateQueue: nil)
    }

    /// Verify hardened zero-cookie / zero-cache configuration of the active ephemeral session.
    public var isEphemeralHardened: Bool {
        let cfg = ephemeralSession.configuration
        return !cfg.httpShouldSetCookies
            && cfg.httpCookieAcceptPolicy == .never
            && cfg.urlCache == nil
            && cfg.httpCookieStorage == nil
    }

    /// Tier 1 (`0 B` egress): Prepare scrubbed share items ready for native OS Share Sheet.
    public func prepareShareItems(
        client: SelfwareSubstrateClient,
        request: OutboundShareRequestModel
    ) throws -> (receipt: OutboundShareReceiptModel, activityItems: [Any]) {
        let receipt = try client.prepareOutboundShare(request)
        guard receipt.allowed else {
            return (receipt, [])
        }
        var items: [Any] = []
        if !receipt.sanitized_text.isEmpty {
            items.append(receipt.sanitized_text)
        }
        if let imgB64 = receipt.scrubbed_image_base64, let imgData = Data(base64Encoded: imgB64) {
            items.append(imgData)
        }
        return (receipt, items)
    }

    #if canImport(UIKit)
    /// Tier 1 (`0 B` egress): Build a native `UIActivityViewController` strictly from Rust-scrubbed items.
    @MainActor
    public func makeActivityViewController(
        client: SelfwareSubstrateClient,
        request: OutboundShareRequestModel
    ) throws -> (receipt: OutboundShareReceiptModel, controller: UIActivityViewController?) {
        let (receipt, items) = try prepareShareItems(client: client, request: request)
        guard receipt.allowed, !items.isEmpty else {
            return (receipt, nil)
        }
        let vc = UIActivityViewController(activityItems: items, applicationActivities: nil)
        return (receipt, vc)
    }
    #endif

    private func snapshotSessionAndOwner() -> (session: URLSession, ownerKey: String) {
        sessionLock.lock()
        defer { sessionLock.unlock() }
        return (ephemeralSession, sessionOwnerKey)
    }

    /// Alias for `executeAuthorizedPull` routed strictly through `AirGapPolicyController` (`P1 #5` & `P1 #8`).
    public func pullAuthorizedGet(
        client: SelfwareSubstrateClient,
        grantId: String,
        url: String
    ) async throws -> CalmDigestPromptEnvelopeModel {
        try await executeAuthorizedPull(client: client, grantId: grantId, url: url)
    }

    /// Tier 2: Execute a Rust-authorized strict `GET` pull over ephemeral zero-cookie `URLSession`
    /// gated through `AirGapPolicyController` (redirect-blocking delegate + hard response byte cap)
    /// and ingest into `tools = []` quarantine.
    public func executeAuthorizedPull(
        client: SelfwareSubstrateClient,
        grantId: String,
        url: String
    ) async throws -> CalmDigestPromptEnvelopeModel {
        if policyController.airGapHardLocked {
            _ = try? client.recordNetworkOutcome(
                NetworkSocketOutcome(
                    purpose: "social_airlock_pull",
                    url: url,
                    method: "GET",
                    txBytes: 0,
                    rxBytes: 0,
                    txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                    blocked: true,
                    blockReason: "air_gap_hard_locked",
                    hardLocked: true
                )
            )
            throw AirGapNetworkError.hardLockEngaged
        }

        let auth = try client.authorizeSocialFetch(grantId: grantId, method: "GET", url: url)
        guard auth.method == "GET", !auth.allow_redirects, !auth.allow_cookies else {
            throw SelfwareCoreError.backendError("Social fetch failed strict read-only contract")
        }
        guard let targetURL = URL(string: auth.url) else {
            throw SelfwareCoreError.backendError("Invalid authorized social URL")
        }
        var req = URLRequest(url: targetURL)
        req.httpMethod = "GET"
        req.httpShouldHandleCookies = false
        req.cachePolicy = .reloadIgnoringLocalAndRemoteCacheData
        for (k, v) in auth.static_headers {
            req.setValue(v, forHTTPHeaderField: k)
        }
        if auth.requires_byo_bearer_header {
            guard let token = tokenStore.loadBearerToken(), !token.isEmpty else {
                throw SelfwareCoreError.backendError("Missing Keychain BYO read-only Bearer token")
            }
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }

        let txBytes = AirGapNetworkController.estimateHttpRequestTxBytes(for: req)
        let (activeSession, ownerKey) = snapshotSessionAndOwner()

        let (data, response, measuredIp): (Data, URLResponse, String?) = try await withCheckedThrowingContinuation { cont in
            final class PullTokenBox: @unchecked Sendable {
                private let lock = NSLock()
                var token: UUID?
                var taskId: Int = -1
            }
            let box = PullTokenBox()
            let sessionDelegate = self.delegate
            let policy = self.policyController

            let task = activeSession.dataTask(with: req) { data, response, error in
                policy.completeTask(box.token)
                let telemetry = sessionDelegate.consumeTaskTelemetry(taskIdentifier: box.taskId)
                if let violation = telemetry.violation {
                    cont.resume(throwing: violation)
                    return
                }
                if policy.airGapHardLocked {
                    cont.resume(throwing: AirGapNetworkError.cancelledByHardLock)
                    return
                }
                if let error {
                    let nsErr = error as NSError
                    if nsErr.code == NSURLErrorCancelled && policy.airGapHardLocked {
                        cont.resume(throwing: AirGapNetworkError.cancelledByHardLock)
                    } else {
                        cont.resume(throwing: error)
                    }
                    return
                }
                guard let response else {
                    cont.resume(throwing: SelfwareCoreError.backendError("Missing HTTP response in social airlock pull"))
                    return
                }
                cont.resume(returning: (data ?? Data(), response, telemetry.remoteIp))
            }
            box.taskId = task.taskIdentifier
            guard let token = policy.authorizeAndRegisterTask(
                task: task,
                purpose: .authorizedSocialAirlockPull,
                url: targetURL,
                session: activeSession,
                ownerKey: ownerKey
            ) else {
                task.cancel()
                _ = try? client.recordNetworkOutcome(
                    NetworkSocketOutcome(
                        purpose: auth.egress_purpose,
                        url: auth.url,
                        method: "GET",
                        txBytes: 0,
                        rxBytes: 0,
                        txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                        blocked: true,
                        blockReason: "air_gap_hard_locked",
                        hardLocked: true
                    )
                )
                cont.resume(throwing: AirGapNetworkError.hardLockEngaged)
                return
            }
            box.token = token
            task.resume()
        }

        let statusCode = (response as? HTTPURLResponse)?.statusCode
        _ = try? client.recordNetworkOutcome(
            NetworkSocketOutcome(
                purpose: auth.egress_purpose,
                url: auth.url,
                resolvedIp: measuredIp,
                method: "GET",
                statusCode: statusCode,
                txBytes: txBytes,
                rxBytes: UInt64(data.count),
                txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                blocked: !(statusCode.map { (200..<300).contains($0) } ?? false),
                hardLocked: policyController.airGapHardLocked
            )
        )

        guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode) else {
            let code = statusCode ?? -1
            throw SelfwareCoreError.backendError("Social airlock HTTP pull rejected or redirected (status \(code))")
        }
        guard data.count <= auth.max_response_bytes else {
            throw SelfwareCoreError.backendError("Social response \(data.count) B exceeds cap \(auth.max_response_bytes) B")
        }
        guard let rawBody = String(data: data, encoding: .utf8) else {
            throw SelfwareCoreError.decodingFailed(operation: "social_fetch", detail: "Non-UTF-8 response body")
        }
        return try client.ingestSocialFeedAndBuildDigestPrompt(channel: auth.channel, rawBody: rawBody)
    }

    /// Instant Panic Kill-Switch & Shred: wipes Rust RAM tokens/grants/quarantine, deletes
    /// Keychain BYO token slot, and recycles the ephemeral `URLSession`.
    public func panicRevokeAndShred(client: SelfwareSubstrateClient) throws -> SocialPanicWipeReceiptModel {
        _ = tokenStore.deleteAllTokens()
        sessionLock.lock()
        let oldOwner = sessionOwnerKey
        let oldSession = ephemeralSession
        let newOwner = "SocialAirlockBridge.\(UUID().uuidString)"
        let newSession = Self.makeHardenedEphemeralSession(delegate: delegate)
        sessionOwnerKey = newOwner
        ephemeralSession = newSession
        sessionLock.unlock()

        policyController.unregisterSession(ownerKey: oldOwner)
        oldSession.invalidateAndCancel()
        policyController.registerSession(newSession, ownerKey: newOwner)
        return try client.panicWipeSocialAirlock()
    }
}
