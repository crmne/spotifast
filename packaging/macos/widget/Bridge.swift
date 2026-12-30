import Foundation
import WidgetKit

private struct Update: Decodable {
    var song: Song
    /// The covers in `Store.coverFile` order.
    var covers: [String?]
}

private let queue = DispatchQueue(label: "rocks.spotifast.widget")
private var onCommand: (@convention(c) (UInt8) -> Void)?
private var shownCovers: [Int: String] = [:]
private let upNextLock = NSLock()
private var upNextPlaced = false

@_cdecl("spotifast_widget_start")
public func start(_ callback: @escaping @convention(c) (UInt8) -> Void) {
    onCommand = callback
    for command in Command.allCases {
        CFNotificationCenterAddObserver(
            CFNotificationCenterGetDarwinNotifyCenter(), nil,
            { _, _, name, _, _ in
                guard let name = name?.rawValue,
                    let command = Command.allCases.first(where: { $0.notification == name })
                else { return }
                onCommand?(command.rawValue)
            },
            command.notification, nil, .deliverImmediately)
    }
}

@_cdecl("spotifast_widget_update")
public func update(_ json: UnsafePointer<CChar>) {
    let data = Data(String(cString: json).utf8)
    queue.async {
        guard let update = try? JSONDecoder().decode(Update.self, from: data) else { return }
        for (number, path) in update.covers.enumerated() { showCover(number, path) }
        Store.write(update.song)
        WidgetCenter.shared.reloadAllTimelines()
    }
    WidgetCenter.shared.getCurrentConfigurations { result in
        guard case .success(let widgets) = result else { return }
        upNextLock.lock()
        upNextPlaced = widgets.contains { $0.kind == "UpNext" }
        upNextLock.unlock()
    }
}

private func showCover(_ number: Int, _ path: String?) {
    guard let file = Store.coverFile(number), path == nil || path != shownCovers[number] else { return }
    if let path, let art = try? Data(contentsOf: URL(fileURLWithPath: path)),
        (try? art.write(to: file, options: .atomic)) != nil
    {
        shownCovers[number] = path
    } else {
        shownCovers[number] = nil
        try? FileManager.default.removeItem(at: file)
    }
}

/// Whether an Up Next widget was on screen at the last update.
@_cdecl("spotifast_widget_shows_queue")
public func showsQueue() -> Bool {
    upNextLock.lock()
    defer { upNextLock.unlock() }
    return upNextPlaced
}

@_cdecl("spotifast_widget_clear")
public func clear() {
    queue.sync {
        Store.write(nil)
        WidgetCenter.shared.reloadAllTimelines()
    }
}
