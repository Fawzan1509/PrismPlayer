import Foundation

/// Semantic version parser and comparator for GitHub release tags.
/// Accepts an optional `v` / `V` prefix and prerelease suffixes such as `-alpha`,
/// `-beta.2`, or `-rc.1`. Build metadata (`+...`) is ignored for precedence.
public struct SemanticVersion: Comparable, Equatable, Sendable, CustomStringConvertible {
    public let major: Int
    public let minor: Int
    public let patch: Int
    public let prerelease: [String]

    public init(major: Int, minor: Int = 0, patch: Int = 0, prerelease: [String] = []) {
        self.major = major
        self.minor = minor
        self.patch = patch
        self.prerelease = prerelease
    }

    public init?(parsing raw: String) {
        var text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return nil }

        if text.hasPrefix("v") || text.hasPrefix("V") {
            text.removeFirst()
        }
        guard !text.isEmpty else { return nil }

        if let plus = text.firstIndex(of: "+") {
            text = String(text[..<plus])
        }

        var prereleasePart: String?
        if let dash = text.firstIndex(of: "-") {
            prereleasePart = String(text[text.index(after: dash)...])
            text = String(text[..<dash])
        }

        let coreParts = text.split(separator: ".", omittingEmptySubsequences: false).map(String.init)
        guard (1...3).contains(coreParts.count) else { return nil }

        var numbers: [Int] = []
        for part in coreParts {
            guard !part.isEmpty, part.allSatisfy({ $0.isASCII && $0.isNumber }), let value = Int(part) else {
                return nil
            }
            numbers.append(value)
        }
        while numbers.count < 3 {
            numbers.append(0)
        }

        var pre: [String] = []
        if let prereleasePart {
            guard !prereleasePart.isEmpty else { return nil }
            let identifiers = prereleasePart.split(separator: ".", omittingEmptySubsequences: false).map(String.init)
            for identifier in identifiers {
                guard !identifier.isEmpty,
                      identifier.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-") }) else {
                    return nil
                }
                pre.append(identifier)
            }
        }

        self.major = numbers[0]
        self.minor = numbers[1]
        self.patch = numbers[2]
        self.prerelease = pre
    }

    public var description: String {
        let core = "\(major).\(minor).\(patch)"
        return prerelease.isEmpty ? core : "\(core)-\(prerelease.joined(separator: "."))"
    }

    public static func < (lhs: SemanticVersion, rhs: SemanticVersion) -> Bool {
        if lhs.major != rhs.major { return lhs.major < rhs.major }
        if lhs.minor != rhs.minor { return lhs.minor < rhs.minor }
        if lhs.patch != rhs.patch { return lhs.patch < rhs.patch }

        switch (lhs.prerelease.isEmpty, rhs.prerelease.isEmpty) {
        case (true, true):
            return false
        case (true, false):
            return false
        case (false, true):
            return true
        case (false, false):
            break
        }

        for (left, right) in zip(lhs.prerelease, rhs.prerelease) {
            if left == right { continue }
            let leftNumeric = isNumeric(left)
            let rightNumeric = isNumeric(right)
            if leftNumeric && rightNumeric {
                return (Int(left) ?? 0) < (Int(right) ?? 0)
            }
            if leftNumeric != rightNumeric {
                return leftNumeric
            }
            return left < right
        }
        return lhs.prerelease.count < rhs.prerelease.count
    }

    public static func isNewer(candidate: String, than current: String) -> Bool {
        guard let candidateVersion = SemanticVersion(parsing: candidate),
              let currentVersion = SemanticVersion(parsing: current) else {
            return false
        }
        return candidateVersion > currentVersion
    }

    private static func isNumeric(_ value: String) -> Bool {
        !value.isEmpty && value.allSatisfy { $0.isASCII && $0.isNumber }
    }
}

/// Helpers for validating and comparing GitHub release SHA-256 digests.
public enum UpdateDigest {
    /// Accepts `sha256:<64 hex chars>` (or a bare 64-character hex digest) and
    /// returns the lowercase hex string. Returns nil for unsupported or malformed values.
    public static func normalizedExpected(_ raw: String?) -> String? {
        guard let raw else { return nil }
        var text = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if text.hasPrefix("sha256:") {
            text.removeFirst("sha256:".count)
        }
        guard text.count == 64, text.allSatisfy({ $0.isASCII && $0.isHexDigit }) else {
            return nil
        }
        return text
    }

    public static func matches(expectedDigest raw: String?, actualHex: String) -> Bool {
        guard let expected = normalizedExpected(raw) else { return false }
        let actual = actualHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return expected == actual
    }

    public static func hexString<S: Sequence>(_ bytes: S) -> String where S.Element == UInt8 {
        bytes.map { String(format: "%02x", $0) }.joined()
    }
}

/// Minimal Decodable release metadata used by unit tests and `ReleaseSelector`.
public struct ReleaseEntry: Decodable, Equatable, Sendable {
    public let tagName: String
    public let draft: Bool
    public let prerelease: Bool

    public init(tagName: String, draft: Bool = false, prerelease: Bool = false) {
        self.tagName = tagName
        self.draft = draft
        self.prerelease = prerelease
    }

    enum CodingKeys: String, CodingKey {
        case tagName = "tag_name"
        case draft
        case prerelease
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.tagName = try c.decode(String.self, forKey: .tagName)
        self.draft = try c.decodeIfPresent(Bool.self, forKey: .draft) ?? false
        self.prerelease = try c.decodeIfPresent(Bool.self, forKey: .prerelease) ?? false
    }
}

/// Helpers for filtering GitHub `/releases` responses (drafts, pre-releases, empty arrays).
public enum ReleaseSelector {
    /// Default ON while app version is pre-1.0 or explicitly tagged `-alpha` / `-beta`.
    public static func defaultIncludePrereleases(forVersion raw: String) -> Bool {
        let lower = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if lower.contains("-alpha") || lower.contains("-beta") {
            return true
        }
        guard let parsed = SemanticVersion(parsing: raw) else {
            return true
        }
        return parsed.major < 1
    }

    /// Selects the highest semantic-version release from a `/releases` list, always filtering
    /// out drafts and optionally filtering out pre-releases.
    public static func selectLatest<T>(
        from releases: [T],
        includePrereleases: Bool,
        metadata: (T) -> (tagName: String, draft: Bool, prerelease: Bool)
    ) -> T? {
        var best: (item: T, version: SemanticVersion)?
        for item in releases {
            let meta = metadata(item)
            if meta.draft { continue }
            if meta.prerelease && !includePrereleases { continue }
            guard let ver = SemanticVersion(parsing: meta.tagName) else { continue }
            if let currentBest = best {
                if ver > currentBest.version {
                    best = (item, ver)
                }
            } else {
                best = (item, ver)
            }
        }
        return best?.item
    }

    public static func decodeAndSelectLatest(from data: Data, includePrereleases: Bool) throws -> ReleaseEntry? {
        let entries = try JSONDecoder().decode([ReleaseEntry].self, from: data)
        return selectLatest(from: entries, includePrereleases: includePrereleases) {
            ($0.tagName, $0.draft, $0.prerelease)
        }
    }
}
