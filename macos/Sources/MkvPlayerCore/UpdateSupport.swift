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
