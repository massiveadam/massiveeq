import Foundation
import LocalAuthentication
import Security

final class SyncCredentials {
    private let account: String
    private var failure: Error?

    init(directory: URL) {
        account = directory.standardizedFileURL.resolvingSymlinksInPath().path
    }

    private var query: [String: Any] {
        let context = LAContext()
        context.interactionNotAllowed = true
        return [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: "org.massiveeq.MassiveEQ.sync",
         kSecAttrAccount as String: account,
         kSecAttrSynchronizable as String: false,
         kSecUseAuthenticationContext as String: context]
    }

    func load() throws -> String? {
        var query = query
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess, let data = result as? Data,
              let token = String(data: data, encoding: .utf8), !token.contains("\0") else {
            throw AudioError("Could not read the sync credential from Keychain (\(status)).")
        }
        return token
    }

    func store(_ token: String?) throws {
        guard let token else {
            let status = SecItemDelete(query as CFDictionary)
            guard status == errSecSuccess || status == errSecItemNotFound else {
                throw AudioError("Could not remove the sync credential from Keychain (\(status)).")
            }
            return
        }
        let value = [kSecValueData as String: Data(token.utf8)]
        var status = SecItemUpdate(query as CFDictionary, value as CFDictionary)
        if status == errSecItemNotFound {
            var item = query.merging(value) { _, new in new }
            item[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            status = SecItemAdd(item as CFDictionary, nil)
        }
        guard status == errSecSuccess else {
            throw AudioError("Could not store the sync credential in Keychain (\(status)).")
        }
    }

    static func request(directory: URL, json: String) throws -> UnsafeMutablePointer<CChar>? {
        let credentials = SyncCredentials(directory: directory)
        let token = try credentials.load()
        let context = Unmanaged.passUnretained(credentials).toOpaque()
        let invoke: (UnsafePointer<CChar>?) -> UnsafeMutablePointer<CChar>? = { token in
            meq_sync(directory.path, json, token, context) { context, token in
                guard let context else { return false }
                let credentials = Unmanaged<SyncCredentials>.fromOpaque(context).takeUnretainedValue()
                do {
                    try credentials.store(token.map { String(cString: $0) })
                    return true
                } catch {
                    credentials.failure = error
                    return false
                }
            }
        }
        let result = token.map { $0.withCString(invoke) } ?? invoke(nil)
        if let failure = credentials.failure {
            if let result { meq_string_free(result) }
            throw failure
        }
        return result
    }
}
