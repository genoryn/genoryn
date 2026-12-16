// Build this helper once on the release Mac and keep it outside the wallet.
// Statically link the release library. No seed is passed to a child process.
import Foundation
import Security

@_silgen_name("genoryn_release")
private func release(_ seed: UnsafeRawPointer, _ message: UnsafeRawPointer?, _ len: Int,
                     _ output: UnsafeMutableRawPointer, _ capacity: Int) -> Int

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}
let args = CommandLine.arguments
guard args.count == 3, ["create", "sign"].contains(args[1]) else {
    fail("Use create <new-public-key-path> or sign <checksums-path>")
}
let create = args[1] == "create"
let source = URL(fileURLWithPath: args[2])
let destination = create ? source : source.appendingPathExtension("sig")
guard !FileManager.default.fileExists(atPath: destination.path) else { fail("Output already exists") }
let message = create ? Data() : try Data(contentsOf: source)
if !create {
    guard source.lastPathComponent == "SHA256SUMS-macOS", message.count < 4096,
          let text = String(data: message, encoding: .utf8) else { fail("Invalid checksum file") }
    let lines = text.split(separator: "\n")
    guard lines.count == 2 else { fail("Expected two packages") }
    for (line, suffix) in zip(lines, ["dmg", "zip"]) {
        let pattern = #"^[a-f0-9]{64}  GenorynKrypton-[0-9]+\.[0-9]+\.[0-9]+-macOS-Universal\."# + suffix + "$"
        guard String(line).range(of:pattern,options:.regularExpression) != nil else { fail("Unexpected package name") }
    }
}
let query: [String: Any] = [
    kSecClass as String: kSecClassGenericPassword,
    kSecAttrService as String: "io.genoryn.krypton.macos.release",
    kSecAttrAccount as String: "hybrid-v1",
    kSecAttrSynchronizable as String: false
]
var seed = Data(count: 128)
if create {
    guard !FileManager.default.fileExists(atPath: args[2]) else { fail("Public key already exists") }
    guard seed.withUnsafeMutableBytes({ SecRandomCopyBytes(kSecRandomDefault, 128, $0.baseAddress!) }) == errSecSuccess else { fail("No system randomness") }
    var add = query
    add[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
    add[kSecValueData as String] = seed
    let status = SecItemAdd(add as CFDictionary, nil)
    guard status == errSecSuccess else { fail("Cannot create a new Keychain item (\(status)). Never overwrite a key.") }
} else {
    var q = query
    q[kSecReturnData as String] = true
    var item: CFTypeRef?
    let status = SecItemCopyMatching(q as CFDictionary, &item)
    guard status == errSecSuccess, let data = item as? Data, data.count == 128 else { fail("Keychain unavailable (\(status)).") }
    seed = data
}
var output = Data(count: 131072)
let written = seed.withUnsafeBytes { secret in
    message.withUnsafeBytes { msg in
        output.withUnsafeMutableBytes { out in
            release(secret.baseAddress!, create ? nil : msg.baseAddress, msg.count, out.baseAddress!, out.count)
        }
    }
}
seed.resetBytes(in: 0..<seed.count)
guard written > 0 && written <= output.count else { fail("Signing failed") }
let text = output.prefix(written).map { String(format: "%02x", $0) }.joined() + "\n"
try Data(text.utf8).write(to: destination, options: .withoutOverwriting)
