import AppIntents
import SwiftUI
import WidgetKit

// MARK: Buttons

/// Shows the press at once, then asks Spotifast for it.
private func send(_ command: Command, change: (inout Song) -> Void = { _ in }) {
    if var song = Store.read() {
        change(&song)
        Store.write(song)
    }
    CFNotificationCenterPostNotification(
        CFNotificationCenterGetDarwinNotifyCenter(),
        CFNotificationName(command.notification), nil, nil, true)
}

struct PlayPauseIntent: AppIntent {
    static let title: LocalizedStringResource = "Play or Pause Spotifast"
    static let isDiscoverable = false

    func perform() async throws -> some IntentResult {
        send(.playPause) { $0.togglePlaying() }
        return .result()
    }
}

struct NextIntent: AppIntent {
    static let title: LocalizedStringResource = "Next Song in Spotifast"
    static let isDiscoverable = false

    func perform() async throws -> some IntentResult {
        send(.next)
        return .result()
    }
}

struct PreviousIntent: AppIntent {
    static let title: LocalizedStringResource = "Previous Song in Spotifast"
    static let isDiscoverable = false

    func perform() async throws -> some IntentResult {
        send(.previous)
        return .result()
    }
}

struct LikeIntent: AppIntent {
    static let title: LocalizedStringResource = "Like Song in Spotifast"
    static let isDiscoverable = false

    func perform() async throws -> some IntentResult {
        send(.like) { $0.saved?.toggle() }
        return .result()
    }
}

// MARK: Timeline

struct SongEntry: TimelineEntry {
    var date = Date()
    var song: Song?
    var covers: [NSImage?] = []

    static func current() -> SongEntry {
        guard let song = Store.read() else { return SongEntry() }
        let covers = (0...song.next.count).map { number in
            Store.coverFile(number).flatMap { NSImage(contentsOf: $0) }
        }
        return SongEntry(song: song, covers: covers)
    }

    static let sample = SongEntry(
        song: Song(
            title: "Song title", artist: "Artist", playing: false, canControl: true,
            saved: true, duration: 200, position: 70, asOf: 0, dark: true,
            top: [0.36, 0.2, 0.5], bottom: [0.13, 0.09, 0.18],
            next: (1...6).map { Song.Next(title: "Next song \($0)", artist: "Artist") }))

    func cover(_ number: Int) -> NSImage? {
        covers.indices.contains(number) ? covers[number] : nil
    }
}

struct SongProvider: TimelineProvider {
    func placeholder(in context: Context) -> SongEntry { .sample }

    func getSnapshot(in context: Context, completion: @escaping (SongEntry) -> Void) {
        let entry = SongEntry.current()
        completion(context.isPreview && entry.song == nil ? .sample : entry)
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<SongEntry>) -> Void) {
        completion(Timeline(entries: [.current()], policy: .never))
    }
}

// MARK: Parts

struct CoverView: View {
    var image: NSImage?
    var size: CGFloat

    var body: some View {
        RoundedRectangle(cornerRadius: max(4, size / 12))
            .fill(.primary.opacity(0.1))
            .overlay {
                if let image {
                    Image(nsImage: image).resizable().aspectRatio(contentMode: .fill)
                } else {
                    Image(systemName: "music.note")
                        .font(.system(size: size / 3))
                        .foregroundStyle(.secondary)
                }
            }
            .frame(width: size, height: size)
            .clipShape(RoundedRectangle(cornerRadius: max(4, size / 12)))
            .accessibilityHidden(true)
    }
}

struct TitleView: View {
    var song: Song?
    var font: Font = .headline
    var lines = 1

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            if let song {
                Text(verbatim: song.title).font(font).lineLimit(lines)
                Text(verbatim: song.artist).font(.caption).foregroundStyle(.secondary).lineLimit(1)
            } else {
                Text("Nothing playing").font(font).lineLimit(lines)
                Text("Click to open Spotifast").font(.caption).foregroundStyle(.secondary).lineLimit(1)
            }
        }
    }
}

struct IconButton<Intent: AppIntent>: View {
    var intent: Intent
    var symbol: String
    var label: LocalizedStringKey

    var body: some View {
        Button(intent: intent) {
            Image(systemName: symbol)
                .font(.system(size: 15, weight: .semibold))
                .frame(width: 30, height: 30)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }
}

struct PlayButton: View {
    var song: Song
    var size: CGFloat = 36

    var body: some View {
        Button(intent: PlayPauseIntent()) {
            Image(systemName: song.playing ? "pause.fill" : "play.fill")
                .font(.system(size: size * 0.42))
                .frame(width: size, height: size)
                .background(.primary.opacity(0.16), in: Circle())
        }
        .buttonStyle(.plain)
        .disabled(!song.canControl)
        .accessibilityLabel(song.playing ? "Pause" : "Play")
    }
}

struct LikeButton: View {
    var song: Song

    var body: some View {
        if let saved = song.saved {
            IconButton(
                intent: LikeIntent(), symbol: saved ? "heart.fill" : "heart",
                label: saved ? "Unlike" : "Like")
        }
    }
}

struct TransportView: View {
    var song: Song
    var playSize: CGFloat = 36
    var spacing: CGFloat = 8

    var body: some View {
        HStack(spacing: spacing) {
            IconButton(intent: PreviousIntent(), symbol: "backward.fill", label: "Previous")
                .disabled(!song.canControl)
            PlayButton(song: song, size: playSize)
            IconButton(intent: NextIntent(), symbol: "forward.fill", label: "Next")
                .disabled(!song.canControl)
        }
    }
}

/// The song's progress, which macOS moves by itself while the song plays.
struct SongProgress: View {
    var song: Song

    var body: some View {
        if song.duration > 0 {
            Group {
                if song.playing {
                    ProgressView(
                        timerInterval: song.start...song.start.addingTimeInterval(song.duration),
                        countsDown: false, label: { EmptyView() }, currentValueLabel: { EmptyView() })
                } else {
                    ProgressView(value: min(song.position, song.duration), total: song.duration)
                }
            }
            .progressViewStyle(.linear)
            .tint(.primary)
            .accessibilityLabel("Progress")
        }
    }
}

/// The song's own colour, as Spotifast shows it, behind text that reads on it.
struct SongColors: ViewModifier {
    @Environment(\.widgetRenderingMode) private var mode
    @Environment(\.colorScheme) private var scheme
    var song: Song?

    func body(content: Content) -> some View {
        content
            .environment(\.colorScheme, songScheme)
            .containerBackground(for: .widget) { SongBackground(song: song) }
    }

    private var songScheme: ColorScheme {
        guard let song, mode == .fullColor else { return scheme }
        return song.dark ? .dark : .light
    }
}

struct SongBackground: View {
    var song: Song?

    var body: some View {
        if let song {
            LinearGradient(
                colors: [Color(channels: song.top), Color(channels: song.bottom)],
                startPoint: .top, endPoint: .bottom)
        } else {
            Rectangle().fill(.background)
        }
    }
}

extension Color {
    init(channels: [Double]) {
        self = channels.count == 3 ? Color(red: channels[0], green: channels[1], blue: channels[2]) : .gray
    }
}

struct FamilyReader<Content: View>: View {
    @Environment(\.widgetFamily) private var family
    @ViewBuilder var content: (WidgetFamily) -> Content

    var body: some View { content(family) }
}

// MARK: Now Playing

struct NowPlayingView: View {
    var entry: SongEntry
    var family: WidgetFamily

    var body: some View {
        switch family {
        case .systemMedium: NowPlayingMedium(entry: entry)
        case .systemLarge: NowPlayingLarge(entry: entry)
        default: NowPlayingSmall(entry: entry)
        }
    }
}

struct NowPlayingSmall: View {
    var entry: SongEntry

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top) {
                CoverView(image: entry.cover(0), size: 64)
                Spacer()
                if let song = entry.song { PlayButton(song: song) }
            }
            Spacer(minLength: 6)
            TitleView(song: entry.song, lines: 2)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
    }
}

struct NowPlayingMedium: View {
    var entry: SongEntry

    var body: some View {
        HStack(spacing: 14) {
            CoverView(image: entry.cover(0), size: 124)
            VStack(alignment: .leading, spacing: 0) {
                TitleView(song: entry.song, lines: 2)
                Spacer(minLength: 4)
                if let song = entry.song {
                    SongProgress(song: song)
                    Spacer(minLength: 4)
                    HStack {
                        TransportView(song: song, spacing: 4)
                        Spacer(minLength: 0)
                        LikeButton(song: song)
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(maxHeight: .infinity)
    }
}

struct NowPlayingLarge: View {
    var entry: SongEntry

    var body: some View {
        VStack(spacing: 10) {
            CoverView(image: entry.cover(0), size: 180)
            HStack {
                TitleView(song: entry.song, font: .title3.bold())
                Spacer(minLength: 4)
                if let song = entry.song { LikeButton(song: song) }
            }
            if let song = entry.song {
                SongProgress(song: song)
                TransportView(song: song, playSize: 42, spacing: 24)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

struct NowPlayingWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "NowPlaying", provider: SongProvider()) { entry in
            FamilyReader { NowPlayingView(entry: entry, family: $0) }
                .modifier(SongColors(song: entry.song))
        }
        .configurationDisplayName("Now Playing")
        .description("The playing song and its controls.")
        .supportedFamilies([.systemSmall, .systemMedium, .systemLarge])
    }
}

// MARK: Album Cover

struct AlbumCoverView: View {
    var entry: SongEntry

    var body: some View {
        TitleView(song: entry.song)
            .shadow(color: .black.opacity(0.6), radius: 3)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomLeading)
            .environment(\.colorScheme, .dark)
    }
}

struct AlbumCoverBackground: View {
    var image: NSImage?

    var body: some View {
        Color(white: 0.12)
            .overlay {
                if let image { Image(nsImage: image).resizable().aspectRatio(contentMode: .fill) }
            }
            .overlay {
                LinearGradient(
                    colors: [.clear, .black.opacity(0.8)], startPoint: .center, endPoint: .bottom)
            }
            .clipped()
    }
}

struct AlbumCoverWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "AlbumCover", provider: SongProvider()) { entry in
            AlbumCoverView(entry: entry)
                .containerBackground(for: .widget) { AlbumCoverBackground(image: entry.cover(0)) }
        }
        .configurationDisplayName("Album Cover")
        .description("The playing song's cover, edge to edge.")
        .supportedFamilies([.systemSmall, .systemLarge])
        .containerBackgroundRemovable(false)
    }
}

// MARK: Up Next

struct UpNextView: View {
    var entry: SongEntry
    var family: WidgetFamily

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if family == .systemLarge {
                HStack(spacing: 10) {
                    CoverView(image: entry.cover(0), size: 52)
                    TitleView(song: entry.song)
                    Spacer(minLength: 0)
                    if let song = entry.song { PlayButton(song: song) }
                }
            }
            Text("Up Next").font(.caption.bold()).foregroundStyle(.secondary)
            if next.isEmpty {
                Text("No songs up next").font(.callout).foregroundStyle(.secondary)
            }
            // The queue can hold a song twice, so its place identifies a row.
            ForEach(Array(next.enumerated()), id: \.offset) { number, song in
                HStack(spacing: 8) {
                    CoverView(image: entry.cover(number + 1), size: 30)
                    VStack(alignment: .leading, spacing: 0) {
                        Text(verbatim: song.title).font(.callout.weight(.medium)).lineLimit(1)
                        Text(verbatim: song.artist).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
                    }
                }
            }
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private var next: ArraySlice<Song.Next> {
        (entry.song?.next ?? []).prefix(family == .systemLarge ? 6 : 3)
    }
}

struct UpNextWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "UpNext", provider: SongProvider()) { entry in
            FamilyReader { UpNextView(entry: entry, family: $0) }
                .modifier(SongColors(song: entry.song))
        }
        .configurationDisplayName("Up Next")
        .description("The next songs in the queue.")
        .supportedFamilies([.systemMedium, .systemLarge])
    }
}

// MARK: Controls

struct ControlsView: View {
    var entry: SongEntry

    var body: some View {
        VStack(spacing: 0) {
            if let song = entry.song {
                Text(verbatim: song.title).font(.caption.bold()).lineLimit(1)
                Spacer(minLength: 4)
                TransportView(song: song, playSize: 52, spacing: 2)
                Spacer(minLength: 4)
                LikeButton(song: song).frame(height: 28)
            } else {
                TitleView()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

struct ControlsWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "Controls", provider: SongProvider()) { entry in
            ControlsView(entry: entry).modifier(SongColors(song: entry.song))
        }
        .configurationDisplayName("Controls")
        .description("Playback buttons and Like.")
        .supportedFamilies([.systemSmall])
    }
}

@main
struct SpotifastWidgets: WidgetBundle {
    var body: some Widget {
        NowPlayingWidget()
        AlbumCoverWidget()
        UpNextWidget()
        ControlsWidget()
    }
}
