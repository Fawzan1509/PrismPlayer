import Foundation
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

    @Test func defaultPrereleaseToggleMatchesVersion() {
        #expect(ReleaseSelector.defaultIncludePrereleases(forVersion: "0.2.0") == true)
        #expect(ReleaseSelector.defaultIncludePrereleases(forVersion: "0.1.0-alpha") == true)
        #expect(ReleaseSelector.defaultIncludePrereleases(forVersion: "1.2.0-beta.1") == true)
        #expect(ReleaseSelector.defaultIncludePrereleases(forVersion: "1.0.0") == false)
        #expect(ReleaseSelector.defaultIncludePrereleases(forVersion: "2.3.1") == false)
    }

    @Test func releasesParsingFiltersDraftsRespectsPrereleaseAndHandlesEmpty() throws {
        // 1. Empty array -> nil (no crash, no 404 alert)
        let empty = try ReleaseSelector.decodeAndSelectLatest(from: Data("[]".utf8), includePrereleases: true)
        #expect(empty == nil)

        // 2. Mixed drafts, pre-releases, and stable releases
        let json = """
        [
          { "tag_name": "v9.9.9", "draft": true, "prerelease": false },
          { "tag_name": "v0.3.0-alpha", "draft": false, "prerelease": true },
          { "tag_name": "v0.1.0-alpha", "draft": false, "prerelease": true },
          { "tag_name": "v0.2.0", "draft": false, "prerelease": false }
        ]
        """
        let withPre = try ReleaseSelector.decodeAndSelectLatest(from: Data(json.utf8), includePrereleases: true)
        #expect(withPre?.tagName == "v0.3.0-alpha")

        let stableOnly = try ReleaseSelector.decodeAndSelectLatest(from: Data(json.utf8), includePrereleases: false)
        #expect(stableOnly?.tagName == "v0.2.0")

        // 3. Only pre-releases available with includePrereleases == false -> nil
        let preOnlyJSON = #"[{"tag_name":"v0.1.0-alpha","draft":false,"prerelease":true}]"#
        let noStable = try ReleaseSelector.decodeAndSelectLatest(from: Data(preOnlyJSON.utf8), includePrereleases: false)
        #expect(noStable == nil)
        let foundPre = try ReleaseSelector.decodeAndSelectLatest(from: Data(preOnlyJSON.utf8), includePrereleases: true)
        #expect(foundPre?.tagName == "v0.1.0-alpha")
    }
}
