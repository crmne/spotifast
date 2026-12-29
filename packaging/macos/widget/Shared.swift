import Foundation

struct Song: Codable {
    struct Next: Codable {
        var title: String
        var artist: String
    }

    var title: String
    var artist: String
    var playing: Bool
    var canControl: Bool
    /// `nil` when Spotifast does not know whether the song is liked.
    var saved: Bool?
    var duration: Double
    /// Seconds into the song at `asOf`, a Unix time.
    var position: Double
    var asOf: Double
    var dark: Bool
    var top: [Double]
    var bottom: [Double]
    var next: [Next]

    /// When the song would have started to be where it is now.
    var start: Date { Date(timeIntervalSince1970: asOf - position) }

    mutating func togglePlaying(now: Double = Date().timeIntervalSince1970) {
        if playing { position = min(position + now - asOf, duration) }
        asOf = now
        playing.toggle()
    }
}

/// What a widget's button asks of Spotifast. The numbers match mac_widget.rs.
enum Command: UInt8, CaseIterable {
    case playPause, next, previous, like

    var notification: CFString { "\(Store.group).command\(rawValue)" as CFString }
}

/// The app group folder through which Spotifast and its sandboxed widgets share the playing song.
enum Store {
    static let group = Bundle.main.object(forInfoDictionaryKey: "SpotifastAppGroup") as? String ?? ""

    static var folder: URL? {
        group.isEmpty
            ? nil
            : FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: group)
    }
    static var songFile: URL? { folder?.appendingPathComponent("song.json") }

    /// The playing song's cover is number 0, and those of the next songs follow.
    static func coverFile(_ number: Int) -> URL? {
        folder?.appendingPathComponent("cover\(number)")
    }

    static func read() -> Song? {
        guard let songFile, let data = try? Data(contentsOf: songFile) else { return nil }
        return try? JSONDecoder().decode(Song.self, from: data)
    }

    static func write(_ song: Song?) {
        guard let folder, let songFile else { return }
        guard let song, let data = try? JSONEncoder().encode(song) else {
            try? FileManager.default.removeItem(at: songFile)
            return
        }
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try? data.write(to: songFile, options: .atomic)
    }
}
