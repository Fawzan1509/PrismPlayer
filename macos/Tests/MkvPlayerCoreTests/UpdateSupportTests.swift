import Testing
@testable import MkvPlayerCore

@Suite("UpdateSupport")
struct UpdateSupportTests {
    @Test func semverTagComparisonWithPrefixAndPrerelease() {
        #expect(SemanticVersion(parsing: "v0.2.0") == SemanticVersion(parsing: "0.2.0"))
        #expect(SemanticVersion(parsing: "V1.2.3") == SemanticVersion(parsing: "1.2.3"))

        let alpha = SemanticVersion(parsing: "0.1.0-alpha")
        let release = SemanticVersion(parsing: "v0.2.0")
        #expect(alpha != nil && release != nil)
        #expect(alpha! < release!)

        #expect(SemanticVersion.isNewer(candidate: "v0.2.0", than: "0.1.0-alpha"))
        #expect(SemanticVersion.isNewer(candidate: "0.2.0", than: "0.2.0-alpha"))
        #expect(SemanticVersion.isNewer(candidate: "0.2.0-beta.1", than: "0.2.0-alpha.9"))
        #expect(!SemanticVersion.isNewer(candidate: "0.1.0-alpha", than: "0.2.0"))
        #expect(!SemanticVersion.isNewer(candidate: "v0.2.0", than: "0.2.0"))
    }

    @Test func semverPrereleaseOrdering() {
        #expect(SemanticVersion(parsing: "0.2.0-alpha")! < SemanticVersion(parsing: "0.2.0-beta")!)
        #expect(SemanticVersion(parsing: "0.2.0-beta.2")! < SemanticVersion(parsing: "0.2.0-beta.10")!)
        #expect(SemanticVersion(parsing: "0.2.0-alpha")! < SemanticVersion(parsing: "0.2.0-alpha.1")!)
        #expect(SemanticVersion(parsing: "0.2.0-1")! < SemanticVersion(parsing: "0.2.0-alpha")!)
        #expect(SemanticVersion(parsing: "0.2.0-rc.1")! < SemanticVersion(parsing: "0.2.0")!)
        #expect(SemanticVersion(parsing: "0.2.0-alpha")! < SemanticVersion(parsing: "0.2.0-beta.1")!)
    }

    @Test func semverMissingComponentsAndInvalidInputs() {
        #expect(SemanticVersion(parsing: "v0.2") == SemanticVersion(major: 0, minor: 2, patch: 0))
        #expect(SemanticVersion(parsing: "0.2.0+build.5") == SemanticVersion(major: 0, minor: 2, patch: 0))
        #expect(SemanticVersion(parsing: "v") == nil)
        #expect(SemanticVersion(parsing: "not-a-version") == nil)
        #expect(SemanticVersion(parsing: "0.2.0-") == nil)
        #expect(SemanticVersion(parsing: "1.2.3.4") == nil)
        #expect(!SemanticVersion.isNewer(candidate: "invalid", than: "0.2.0"))
    }

    @Test func sha256DigestNormalizationAndMatching() {
        let hex = String(repeating: "a", count: 64)
        let mixed = String(repeating: "A", count: 64)
        #expect(UpdateDigest.normalizedExpected("sha256:\(hex)") == hex)
        #expect(UpdateDigest.normalizedExpected("  SHA256:\(mixed)  ") == hex)
        #expect(UpdateDigest.normalizedExpected(mixed) == hex)
        #expect(UpdateDigest.matches(expectedDigest: "sha256:\(hex)", actualHex: mixed))
        #expect(UpdateDigest.matches(expectedDigest: mixed, actualHex: hex))

        let other = String(repeating: "b", count: 64)
        #expect(!UpdateDigest.matches(expectedDigest: "sha256:\(hex)", actualHex: other))
        #expect(UpdateDigest.normalizedExpected("sha256:\(hex.dropLast())") == nil)
        #expect(UpdateDigest.normalizedExpected("sha512:\(hex)") == nil)
        #expect(UpdateDigest.normalizedExpected(String(repeating: "z", count: 64)) == nil)
        #expect(UpdateDigest.normalizedExpected(nil) == nil)
        #expect(!UpdateDigest.matches(expectedDigest: "sha256:\(hex)", actualHex: "deadbeef"))

        let bytes: [UInt8] = [0x00, 0x0f, 0xa5, 0xff]
        #expect(UpdateDigest.hexString(bytes) == "000fa5ff")
    }
}
