import Foundation

struct SubtitleCue: Identifiable, Equatable {
    let id: Int
    let start: Double
    let end: Double
    let text: String
    let isItalic: Bool
    let isBold: Bool
    let topAligned: Bool

    init(
        id: Int,
        start: Double,
        end: Double,
        text: String,
        isItalic: Bool = false,
        isBold: Bool = false,
        topAligned: Bool = false
    ) {
        self.id = id
        self.start = start
        self.end = end
        self.text = text
        self.isItalic = isItalic
        self.isBold = isBold
        self.topAligned = topAligned
    }
}

struct ActiveSubtitleLine: Equatable {
    let text: String
    let isItalic: Bool
    let isBold: Bool
    let topAligned: Bool
}

enum SubtitleParser {
    /// Parses WebVTT (.vtt), SubRip (.srt), and basic ASS/SSA (.ass/.ssa) dialogue lines
    /// while preserving italics, bold, and top-screen alignment hints.
    static func parse(_ raw: String) -> [SubtitleCue] {
        let normalized = raw
            .replacingOccurrences(of: "\u{FEFF}", with: "")
            .replacingOccurrences(of: "\r\n", with: "\n")
            .replacingOccurrences(of: "\r", with: "\n")

        if normalized.contains("[Events]") && normalized.contains("Dialogue:") {
            return parseASS(normalized)
        }

        let blocks = normalized.components(separatedBy: "\n\n")
        var cues: [SubtitleCue] = []
        var nextId = 0

        for block in blocks {
            let lines = block
                .split(separator: "\n", omittingEmptySubsequences: false)
                .map { String($0) }
            guard let timingIdx = lines.firstIndex(where: { $0.contains("-->") }) else {
                continue
            }
            let timingLine = lines[timingIdx]
            let parts = timingLine.components(separatedBy: "-->")
            guard parts.count == 2 else { continue }

            guard
                let start = parseTimestamp(parts[0]),
                let end = parseTimestamp(parts[1])
            else { continue }

            let rawJoined = lines.suffix(from: timingIdx + 1).joined(separator: "\n")
            let topAligned = detectTopAlignment(timingLine: timingLine, body: rawJoined)
            let isItalic = rawJoined.contains("<i>") || rawJoined.contains("{\\i1")
            let isBold = rawJoined.contains("<b>") || rawJoined.contains("{\\b1")

            let textLines = lines.suffix(from: timingIdx + 1)
                .map { stripBasicTags($0).trimmingCharacters(in: .whitespaces) }
                .filter { !$0.isEmpty }
            guard !textLines.isEmpty else { continue }

            cues.append(SubtitleCue(
                id: nextId,
                start: start,
                end: max(end, start + 0.1),
                text: textLines.joined(separator: "\n"),
                isItalic: isItalic,
                isBold: isBold,
                topAligned: topAligned
            ))
            nextId += 1
        }

        return cues.sorted { $0.start < $1.start }
    }

    private static func parseASS(_ raw: String) -> [SubtitleCue] {
        var cues: [SubtitleCue] = []
        var nextId = 0
        for line in raw.components(separatedBy: "\n") {
            guard line.hasPrefix("Dialogue:") else { continue }
            let rest = line.dropFirst("Dialogue:".count).trimmingCharacters(in: .whitespaces)
            // Standard ASS Dialogue has 9 commas before the Text payload.
            let fields = rest.split(separator: ",", maxSplits: 9, omittingEmptySubsequences: false)
            guard fields.count == 10 else { continue }
            guard let start = parseTimestamp(String(fields[1])),
                  let end = parseTimestamp(String(fields[2])) else { continue }
            let body = String(fields[9]).replacingOccurrences(of: "\\N", with: "\n").replacingOccurrences(of: "\\n", with: "\n")
            let topAligned = detectTopAlignment(timingLine: "", body: body)
            let isItalic = body.contains("{\\i1") || body.contains("\\i1")
            let isBold = body.contains("{\\b1") || body.contains("\\b1")
            let cleaned = stripBasicTags(body).trimmingCharacters(in: .whitespacesAndNewlines)
            guard !cleaned.isEmpty else { continue }
            cues.append(SubtitleCue(
                id: nextId,
                start: start,
                end: max(end, start + 0.1),
                text: cleaned,
                isItalic: isItalic,
                isBold: isBold,
                topAligned: topAligned
            ))
            nextId += 1
        }
        return cues.sorted { $0.start < $1.start }
    }

    static func activeLine(in cues: [SubtitleCue], at time: Double) -> ActiveSubtitleLine? {
        guard !cues.isEmpty else { return nil }
        var low = 0
        var high = cues.count
        while low < high {
            let mid = (low + high) / 2
            if cues[mid].start <= time {
                low = mid + 1
            } else {
                high = mid
            }
        }
        let upper = min(low, cues.count)
        let lower = max(0, upper - 5)
        let matching = cues[lower..<upper].filter { $0.start <= time && time <= $0.end }
        guard let first = matching.first else { return nil }
        return ActiveSubtitleLine(
            text: matching.map(\.text).joined(separator: "\n"),
            isItalic: matching.contains(where: \.isItalic),
            isBold: matching.contains(where: \.isBold),
            topAligned: first.topAligned
        )
    }

    static func activeText(in cues: [SubtitleCue], at time: Double) -> String? {
        activeLine(in: cues, at: time)?.text
    }

    private static func detectTopAlignment(timingLine: String, body: String) -> Bool {
        if body.contains("\\an7") || body.contains("\\an8") || body.contains("\\an9") {
            return true
        }
        if let range = timingLine.range(of: "line:") {
            let after = timingLine[range.upperBound...].prefix { $0.isNumber || $0 == "." }
            if let pct = Double(after), pct >= 0 && pct <= 30 {
                return true
            }
        }
        return false
    }

    private static func parseTimestamp(_ raw: String) -> Double? {
        let token = raw
            .trimmingCharacters(in: .whitespaces)
            .split(separator: " ")
            .first
            .map { String($0).replacingOccurrences(of: ",", with: ".") }
        guard let token else { return nil }

        let segments = token.split(separator: ":").compactMap { Double($0) }
        switch segments.count {
        case 3: return segments[0] * 3600 + segments[1] * 60 + segments[2]
        case 2: return segments[0] * 60 + segments[1]
        default: return nil
        }
    }

    private static func stripBasicTags(_ line: String) -> String {
        line.replacingOccurrences(of: "<[^>]+>", with: "", options: .regularExpression)
            .replacingOccurrences(of: "\\{\\\\[^}]*\\}", with: "", options: .regularExpression)
    }
}
