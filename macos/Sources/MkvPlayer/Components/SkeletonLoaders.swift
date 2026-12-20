import SwiftUI

struct PosterSkeletonRow: View {
    var count: Int = 6

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 14) {
                ForEach(0..<count, id: \.self) { _ in
                    VStack(alignment: .leading, spacing: 7) {
                        RoundedRectangle(cornerRadius: AIOTheme.radiusMD, style: .continuous)
                            .fill(AIOTheme.card)
                            .overlay(
                                RoundedRectangle(cornerRadius: AIOTheme.radiusMD, style: .continuous)
                                    .stroke(AIOTheme.border, lineWidth: 1)
                            )
                            .frame(width: 148, height: 219)
                        RoundedRectangle(cornerRadius: 4)
                            .fill(AIOTheme.card)
                            .frame(width: 112, height: 11)
                        RoundedRectangle(cornerRadius: 4)
                            .fill(AIOTheme.card.opacity(0.6))
                            .frame(width: 64, height: 9)
                    }
                }
            }
        }
    }
}

struct StreamSkeletonList: View {
    var count: Int = 5

    var body: some View {
        VStack(spacing: 8) {
            ForEach(0..<count, id: \.self) { _ in
                HStack(spacing: 12) {
                    RoundedRectangle(cornerRadius: 8)
                        .fill(AIOTheme.elevated)
                        .frame(width: 34, height: 34)
                    VStack(alignment: .leading, spacing: 8) {
                        HStack(spacing: 6) {
                            RoundedRectangle(cornerRadius: 5).fill(AIOTheme.elevated).frame(width: 40, height: 18)
                            RoundedRectangle(cornerRadius: 5).fill(AIOTheme.elevated).frame(width: 48, height: 18)
                            RoundedRectangle(cornerRadius: 5).fill(AIOTheme.elevated).frame(width: 78, height: 18)
                            RoundedRectangle(cornerRadius: 5).fill(AIOTheme.elevated).frame(width: 56, height: 18)
                        }
                        RoundedRectangle(cornerRadius: 4)
                            .fill(AIOTheme.elevated.opacity(0.65))
                            .frame(maxWidth: 420)
                            .frame(height: 11)
                    }
                    Spacer()
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .aioCard()
            }
        }
    }
}
