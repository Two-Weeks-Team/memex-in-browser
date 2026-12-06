import CryptoKit
import Foundation
import Security

enum MemoryKeychain {
    private static let service = "dev.memexinbrowser.app.memory-key"

    private enum KeyError: Error {
        case invalidKey
        case keyMissingForExistingStore
        case security(OSStatus)
    }

    private static func identity(home: URL) -> [String: Any] {
        let address = home.standardizedFileURL.resolvingSymlinksInPath().path
        let account = SHA256.hash(data: Data(address.utf8)).map { String(format: "%02x", $0) }.joined()
        return [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecAttrSynchronizable as String: false,
        ]
    }

    static func remove(home: URL) throws {
        let status = SecItemDelete(identity(home: home) as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else {
            throw KeyError.security(status)
        }
    }

    static func loadOrCreate(home: URL) throws -> Data {
        let identity = identity(home: home)
        if let existing = try read(identity) { return existing }

        // A missing key for an existing store is a recovery problem. A new key could never open it.
        let database = home.appendingPathComponent("memory.sqlite3")
        guard !FileManager.default.fileExists(atPath: database.path) else {
            throw KeyError.keyMissingForExistingStore
        }
        let key = try randomKey()
        var item = identity
        item[kSecValueData as String] = key
        let status = SecItemAdd(item as CFDictionary, nil)
        if status == errSecDuplicateItem, let existing = try read(identity) { return existing }
        guard status == errSecSuccess else { throw KeyError.security(status) }
        return key
    }

    static func randomKey() throws -> Data {
        var key = Data(count: 32)
        let status = key.withUnsafeMutableBytes { buffer in
            SecRandomCopyBytes(kSecRandomDefault, buffer.count, buffer.baseAddress!)
        }
        guard status == errSecSuccess else { throw KeyError.security(status) }
        return key
    }

    private static func read(_ identity: [String: Any]) throws -> Data? {
        var query = identity
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess else { throw KeyError.security(status) }
        guard let key = result as? Data, key.count == 32 else { throw KeyError.invalidKey }
        return key
    }
}
