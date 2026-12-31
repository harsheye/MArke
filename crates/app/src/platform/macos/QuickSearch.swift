import AppKit
import ApplicationServices

@MainActor private func restoreRunningWindow(_ app: NSRunningApplication) -> Bool {
    if app.isHidden { app.unhide() }
    if app == .current {
        guard let window = NSApp.windows.first(where: { $0.canBecomeMain && ($0.isMiniaturized || $0.isVisible) }) else { return false }
        if window.isMiniaturized { window.deminiaturize(nil) }
        window.makeKeyAndOrderFront(nil)
        return app.activate(options: [])
    }
    NSApp.yieldActivation(to: app)
    guard AXIsProcessTrusted() else { return false }
    let application = AXUIElementCreateApplication(app.processIdentifier)
    AXUIElementSetMessagingTimeout(application, 0.15)
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(application, kAXWindowsAttribute as CFString, &value) == .success,
          let windows = value as? [AXUIElement], let window = windows.first else { return false }
    AXUIElementSetMessagingTimeout(window, 0.15)
    if AXUIElementCopyAttributeValue(window, kAXMinimizedAttribute as CFString, &value) == .success,
       value as? Bool == true {
        guard AXUIElementSetAttributeValue(window, kAXMinimizedAttribute as CFString, kCFBooleanFalse) == .success else { return false }
    }
    let result = AXUIElementPerformAction(window, kAXRaiseAction as CFString)
    if result != .success { NSLog("Quick Search raise pid %d failed %d", app.processIdentifier, result.rawValue) }
    return result == .success && app.activate(options: [])
}
import UniformTypeIdentifiers
import Carbon.HIToolbox
import CryptoKit
import QuartzCore
import QuickLookThumbnailing

enum SearchAction: UInt8 { case search = 0, marke, open, finder, reveal, folder, activate, quit, setup }

private let signature: OSType = 0x4D524B45
private final class SearchPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override func cancelOperation(_ sender: Any?) { QuickSearch.shared.dismissAnimated() }
}

struct QuickHistory {
    let defaults: UserDefaults
    private let key = "MarkeQuickHistory"
    var paths: [String] { defaults.stringArray(forKey: key) ?? [] }
    func record(_ path: String) {
        defaults.set([path] + paths.filter { $0 != path }.prefix(29), forKey: key)
    }
    func clear() { defaults.removeObject(forKey: key) }
}

struct QuickPins {
    let defaults: UserDefaults
    private let key = "MarkeQuickPinnedPaths"
    var paths: [String] { defaults.stringArray(forKey: key) ?? [] }
    func isPinned(_ path: String) -> Bool { paths.contains(path) }
    func toggle(_ path: String) {
        if isPinned(path) {
            defaults.set(paths.filter { $0 != path }, forKey: key)
        } else {
            defaults.set([path] + paths.filter { $0 != path }, forKey: key)
        }
    }
}

// MARK: - CopyQ-style Persistent Clipboard Manager

enum ClipboardKind: String, Codable {
    case text, link, image, file
}

struct ClipboardEntry: Codable, Identifiable {
    let id: UUID
    var kind: ClipboardKind
    var text: String
    var imageFile: String?
    var filePaths: [String]?
    var note: String
    var tags: [String]
    var pinned: Bool
    var sourceApp: String?
    var createdAt: Date
    var lastUsedAt: Date
    var copyCount: Int
    var contentHash: String

    var title: String {
        if !note.isEmpty { return note }
        switch kind {
        case .image:
            return "Image" + (sourceApp.map { " · \($0)" } ?? "")
        case .file:
            if let first = filePaths?.first {
                let name = URL(fileURLWithPath: first).lastPathComponent
                let extra = (filePaths?.count ?? 1) - 1
                return extra > 0 ? "\(name) (+\(extra))" : name
            }
            return "Files"
        case .link, .text:
            let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
                .replacingOccurrences(of: "\n", with: " ")
            return trimmed.isEmpty ? "(Empty)" : String(trimmed.prefix(120))
        }
    }

    var subtitle: String {
        let formatter = RelativeDateTimeFormatter()
        formatter.unitsStyle = .abbreviated
        let when = formatter.localizedString(for: lastUsedAt, relativeTo: Date())
        var parts = [kind.rawValue.capitalized, when]
        if let app = sourceApp, !app.isEmpty { parts.append(app) }
        if !tags.isEmpty { parts.append(tags.map { "#\($0)" }.joined(separator: " ")) }
        if pinned { parts.insert("Pinned", at: 0) }
        return parts.joined(separator: " · ")
    }
}

@MainActor final class ClipboardStore {
    static let shared = ClipboardStore()
    private(set) var entries: [ClipboardEntry] = []
    var enabled = false {
        didSet {
            if enabled { startMonitoring() } else { stopMonitoring() }
        }
    }
    var limit = 200 {
        didSet { trim() }
    }
    private var timer: Timer?
    private var lastChangeCount = NSPasteboard.general.changeCount
    private var ignoreChangeCount = -1

    private var baseDir: URL {
        #if MARKE_QUICK_TEST
        return URL(fileURLWithPath: ProcessInfo.processInfo.environment["MARKE_QUICK_TEST_DIR"]!, isDirectory: true)
        #else
        let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent("Library/Application Support")
        let dir = appSupport.appendingPathComponent("Arke", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
        #endif
    }

    private var storeURL: URL { baseDir.appendingPathComponent("clipboard_history.json") }
    private var imagesDir: URL {
        let dir = baseDir.appendingPathComponent("ClipboardImages", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    private init() {
        load()
    }

    func startMonitoring() {
        guard timer == nil, enabled else { return }
        lastChangeCount = NSPasteboard.general.changeCount
        timer = Timer.scheduledTimer(withTimeInterval: 0.6, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.pollPasteboard() }
        }
    }

    func stopMonitoring() {
        timer?.invalidate()
        timer = nil
    }

    func pollPasteboard() {
        #if !MARKE_QUICK_TEST
        guard enabled else { return }
        let pb = NSPasteboard.general
        let current = pb.changeCount
        guard current != lastChangeCount else { return }
        lastChangeCount = current
        guard current != ignoreChangeCount else { return }
        let excluded = ["org.nspasteboard.ConcealedType", "org.nspasteboard.TransientType", "org.nspasteboard.AutoGeneratedType"]
        guard !excluded.contains(where: { pb.types?.contains(NSPasteboard.PasteboardType($0)) == true }) else { return }
        capture(from: pb)
        #endif
    }

    @discardableResult
    func captureCurrent(note: String = "", tags: [String] = [], pin: Bool = false) -> ClipboardEntry? {
        return capture(from: NSPasteboard.general, note: note, tags: tags, pin: pin)
    }

    @discardableResult
    private func capture(from pb: NSPasteboard, note: String = "", tags: [String] = [], pin: Bool = false) -> ClipboardEntry? {
        let sourceApp = NSWorkspace.shared.frontmostApplication?.localizedName
        let now = Date()

        if let urls = pb.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL],
           !urls.isEmpty {
            let paths = urls.map(\.path)
            let joined = paths.joined(separator: "\n")
            let hash = sha256("file:" + joined)
            return upsert(kind: .file, text: joined, imageData: nil, filePaths: paths,
                          note: note, tags: tags, pin: pin, sourceApp: sourceApp, hash: hash, now: now)
        }

        if let str = pb.string(forType: .string), !str.isEmpty {
            let trimmed = str.trimmingCharacters(in: .whitespacesAndNewlines)
            let isLink = (trimmed.hasPrefix("http://") || trimmed.hasPrefix("https://"))
                && !trimmed.contains(" ") && URL(string: trimmed) != nil
            let kind: ClipboardKind = isLink ? .link : .text
            let hash = sha256("\(kind.rawValue):" + str)
            return upsert(kind: kind, text: str, imageData: nil, filePaths: nil,
                          note: note, tags: tags, pin: pin, sourceApp: sourceApp, hash: hash, now: now)
        }

        if let img = NSImage(pasteboard: pb),
           let tiff = img.tiffRepresentation,
           let rep = NSBitmapImageRep(data: tiff),
           let png = rep.representation(using: .png, properties: [:]) {
            let hash = sha256Data(png)
            return upsert(kind: .image, text: "Image (\(Int(img.size.width))×\(Int(img.size.height)))",
                          imageData: png, filePaths: nil, note: note, tags: tags, pin: pin,
                          sourceApp: sourceApp, hash: hash, now: now)
        }
        return nil
    }

    @discardableResult
    func addCustom(text: String, note: String = "", tags: [String] = [], pinned: Bool = false) -> ClipboardEntry {
        let now = Date()
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let isLink = (trimmed.hasPrefix("http://") || trimmed.hasPrefix("https://"))
            && !trimmed.contains(" ") && URL(string: trimmed) != nil
        let kind: ClipboardKind = isLink ? .link : .text
        let hash = sha256("\(kind.rawValue):" + text)
        return upsert(kind: kind, text: text, imageData: nil, filePaths: nil,
                      note: note, tags: tags, pin: pinned, sourceApp: "Marke", hash: hash, now: now)
    }

    private func upsert(kind: ClipboardKind, text: String, imageData: Data?, filePaths: [String]?,
                        note: String, tags: [String], pin: Bool, sourceApp: String?,
                        hash: String, now: Date) -> ClipboardEntry {
        if let idx = entries.firstIndex(where: { $0.contentHash == hash }) {
            var existing = entries.remove(at: idx)
            existing.lastUsedAt = now
            existing.copyCount += 1
            if !note.isEmpty { existing.note = note }
            if !tags.isEmpty { existing.tags = Array(Set(existing.tags + tags)).sorted() }
            if pin { existing.pinned = true }
            entries.insert(existing, at: 0)
            sortEntries()
            save()
            return existing
        }

        let id = UUID()
        var imageFile: String?
        if let imageData {
            let fileName = "\(id.uuidString).png"
            let url = imagesDir.appendingPathComponent(fileName)
            try? imageData.write(to: url)
            imageFile = fileName
        }
        let entry = ClipboardEntry(
            id: id, kind: kind, text: text, imageFile: imageFile, filePaths: filePaths,
            note: note, tags: tags, pinned: pin, sourceApp: sourceApp,
            createdAt: now, lastUsedAt: now, copyCount: 1, contentHash: hash
        )
        entries.insert(entry, at: 0)
        trim()
        sortEntries()
        save()
        return entry
    }

    func update(id: UUID, text: String, note: String, tags: [String]) {
        guard let idx = entries.firstIndex(where: { $0.id == id }) else { return }
        if entries[idx].kind == .text || entries[idx].kind == .link {
            entries[idx].text = text
            entries[idx].contentHash = sha256("\(entries[idx].kind.rawValue):" + text)
        }
        entries[idx].note = note
        entries[idx].tags = tags
        entries[idx].lastUsedAt = Date()
        save()
    }

    func togglePin(id: UUID) {
        guard let idx = entries.firstIndex(where: { $0.id == id }) else { return }
        entries[idx].pinned.toggle()
        sortEntries()
        save()
    }

    func delete(id: UUID) {
        guard let idx = entries.firstIndex(where: { $0.id == id }) else { return }
        let removed = entries.remove(at: idx)
        if let img = removed.imageFile {
            try? FileManager.default.removeItem(at: imagesDir.appendingPathComponent(img))
        }
        save()
    }

    func clearUnpinned() {
        let removed = entries.filter { !$0.pinned }
        for item in removed {
            if let img = item.imageFile {
                try? FileManager.default.removeItem(at: imagesDir.appendingPathComponent(img))
            }
        }
        entries.removeAll { !$0.pinned }
        save()
    }

    func copyToPasteboard(_ entry: ClipboardEntry) {
        let pb = NSPasteboard.general
        pb.clearContents()
        switch entry.kind {
        case .file:
            if let paths = entry.filePaths {
                let urls = paths.map { NSURL(fileURLWithPath: $0) }
                pb.writeObjects(urls)
            }
        case .image:
            if let img = image(for: entry) {
                pb.writeObjects([img])
            }
        case .text, .link:
            pb.setString(entry.text, forType: .string)
        }
        ignoreChangeCount = pb.changeCount
        lastChangeCount = pb.changeCount
        if let idx = entries.firstIndex(where: { $0.id == entry.id }) {
            entries[idx].lastUsedAt = Date()
            entries[idx].copyCount += 1
            sortEntries()
            save()
        }
    }

    func image(for entry: ClipboardEntry) -> NSImage? {
        guard let file = entry.imageFile else { return nil }
        return NSImage(contentsOf: imagesDir.appendingPathComponent(file))
    }

    func search(_ query: String) -> [ClipboardEntry] {
        pollPasteboard()
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty { return entries }
        let tokens = trimmed.lowercased().split(whereSeparator: \.isWhitespace).map(String.init)
        return entries.filter { entry in
            let haystack = [
                entry.text,
                entry.note,
                entry.tags.joined(separator: " "),
                entry.sourceApp ?? "",
                entry.kind.rawValue,
                entry.pinned ? "pinned" : ""
            ].joined(separator: " ").lowercased()
            return tokens.allSatisfy { haystack.contains($0) }
        }
    }

    private func sortEntries() {
        entries.sort {
            if $0.pinned != $1.pinned { return $0.pinned && !$1.pinned }
            return $0.lastUsedAt > $1.lastUsedAt
        }
    }

    private func trim() {
        let maxCount = max(10, limit)
        var unpinnedCount = 0
        var kept = [ClipboardEntry]()
        for entry in entries {
            if entry.pinned {
                kept.append(entry)
            } else if unpinnedCount < maxCount {
                kept.append(entry)
                unpinnedCount += 1
            } else if let img = entry.imageFile {
                try? FileManager.default.removeItem(at: imagesDir.appendingPathComponent(img))
            }
        }
        entries = kept
    }

    private func load() {
        guard let data = try? Data(contentsOf: storeURL),
              let decoded = try? JSONDecoder().decode([ClipboardEntry].self, from: data) else { return }
        entries = decoded
        sortEntries()
    }

    private func save() {
        guard let data = try? JSONEncoder().encode(entries) else { return }
        try? data.write(to: storeURL, options: .atomic)
    }

    private func sha256(_ value: String) -> String {
        sha256Data(Data(value.utf8))
    }

    private func sha256Data(_ data: Data) -> String {
        let digest = SHA256.hash(data: data)
        return digest.map { String(format: "%02x", $0) }.joined()
    }
}

// MARK: - Search Hit Model

struct QuickHit {
    let path: String
    let folder: Bool
    var clipboard: ClipboardEntry? = nil

    var isClipboard: Bool { clipboard != nil }
    var url: URL { URL(fileURLWithPath: path, isDirectory: folder) }
    var app: Bool { !isClipboard && folder && url.pathExtension.lowercased() == "app" }

    static func installed(matching query: String) -> [QuickHit] {
        let fm = FileManager.default
        let roots = ["/Applications", "/System/Applications", "/System/Applications/Utilities",
                     fm.homeDirectoryForCurrentUser.appendingPathComponent("Applications").path]
        let tokens = query.lowercased()
            .split(whereSeparator: \.isWhitespace)
            .map { $0.hasSuffix(".app") ? String($0.dropLast(4)) : String($0) }
            .filter { !$0.isEmpty }
        var found = [QuickHit]()
        for root in roots {
            for name in (try? fm.contentsOfDirectory(atPath: root)) ?? [] {
                guard !name.hasPrefix("."), name.lowercased().hasSuffix(".app") else { continue }
                let lower = name.lowercased()
                let matchesAll = !tokens.isEmpty && (
                    name.localizedCaseInsensitiveContains(query) ||
                    tokens.allSatisfy { lower.contains($0) }
                )
                guard matchesAll else { continue }
                let path = root + "/" + name
                if quickAllowed(path) { found.append(QuickHit(path: path, folder: true)) }
            }
        }
        return found.sorted { $0.column(1).localizedStandardCompare($1.column(1)) == .orderedAscending }
    }

    static func recentUserFiles(limit: Int = 10) -> [QuickHit] {
        let fm = FileManager.default
        let home = fm.homeDirectoryForCurrentUser
        let dirs = ["Downloads", "Desktop", "Documents"].map { home.appendingPathComponent($0) }
        let cutoff = Date().addingTimeInterval(-7 * 86400)
        var candidates: [(path: String, folder: Bool, date: Date)] = []
        for dir in dirs {
            guard let items = try? fm.contentsOfDirectory(
                at: dir,
                includingPropertiesForKeys: [.isDirectoryKey, .contentModificationDateKey, .addedToDirectoryDateKey],
                options: [.skipsHiddenFiles]
            ) else { continue }
            for item in items.prefix(150) {
                let path = item.path
                guard quickAllowed(path) else { continue }
                let vals = try? item.resourceValues(forKeys: [.isDirectoryKey, .contentModificationDateKey, .addedToDirectoryDateKey])
                let mod = vals?.addedToDirectoryDate ?? vals?.contentModificationDate ?? Date.distantPast
                if mod >= cutoff {
                    candidates.append((path, vals?.isDirectory ?? false, mod))
                }
            }
        }
        candidates.sort { $0.date > $1.date }
        return candidates.prefix(limit).map { QuickHit(path: $0.path, folder: $0.folder) }
    }

    func matches(_ filter: Int, _ scope: UInt8) -> Bool {
        if isClipboard { return filter == 0 || filter == 5 }
        if filter == 5 { return false }
        if filter == 4 { return app }
        guard scope & (folder ? 2 : 1) != 0, scope & 4 != 0 || !path.hasPrefix("/Volumes/") else { return false }
        return filter == 0 || filter == (app ? 3 : folder ? 2 : 1)
    }

    func column(_ index: Int) -> String {
        if let clip = clipboard {
            switch index {
            case 1: return clip.title
            case 2: return clip.subtitle
            default: return clip.kind.rawValue.capitalized
            }
        }
        switch index {
        case 1: return url.lastPathComponent
        case 2: return url.deletingLastPathComponent().path
        default: return app ? "Application" : folder ? "Folder" : url.pathExtension.isEmpty ? "File" : url.pathExtension.uppercased()
        }
    }
}

private final class QuickAction: NSButton {
    private let glyph = NSImageView()
    private let name = NSTextField(labelWithString: "")
    private let shortcut = NSTextField(labelWithString: "")
    var selected = false { didSet { paint() } }
    private var hovering = false { didSet { paint() } }

    func configure(_ title: String, _ symbol: String, _ key: String) {
        isBordered = false
        wantsLayer = true
        layer?.cornerRadius = 10
        setAccessibilityLabel(title)
        let mid = bounds.midY
        glyph.image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil)
        glyph.frame = NSRect(x: 12, y: mid - 9, width: 19, height: 18)
        name.stringValue = title
        name.font = .systemFont(ofSize: 13.5, weight: .medium)
        name.frame = NSRect(x: 39, y: mid - 10, width: bounds.width - 110, height: 20)
        shortcut.stringValue = key
        shortcut.alignment = .right
        shortcut.font = .systemFont(ofSize: 12.5)
        shortcut.frame = NSRect(x: bounds.width - 70, y: mid - 9, width: 56, height: 18)
        for view in [glyph, name, shortcut] as [NSView] { addSubview(view) }
        addTrackingArea(NSTrackingArea(rect: bounds, options: [.activeAlways, .mouseEnteredAndExited], owner: self))
    }

    override func mouseEntered(with event: NSEvent) { hovering = true }
    override func mouseExited(with event: NSEvent) { hovering = false }
    private func paint() {
        layer?.backgroundColor = selected ? NSColor.controlAccentColor.withAlphaComponent(0.9).cgColor :
            hovering ? NSColor.labelColor.withAlphaComponent(0.08).cgColor : nil
        glyph.contentTintColor = selected ? .white : .labelColor
        name.textColor = selected ? .white : .labelColor
        shortcut.textColor = selected ? .white : .secondaryLabelColor
    }
}

private final class QuickRow: NSButton {
    let stripe = NSView(frame: NSRect(x: 0, y: 14, width: 4, height: 28))
    var context: (() -> NSMenu?)?
    override func menu(for event: NSEvent) -> NSMenu? { context?() }
}

private final class QuickRows: NSView {
    override var isFlipped: Bool { true }
}

final class QuickCategories: NSControl {
    private var buttons = [NSButton]()
    var selectedSegment = 0 { didSet { paint() } }

    init(labels: [String]) {
        super.init(frame: .zero)
        for (index, label) in labels.enumerated() {
            let button = NSButton(title: label, target: self, action: #selector(selectCategory(_:)))
            button.tag = index
            button.isBordered = false
            button.wantsLayer = true
            button.font = .systemFont(ofSize: 13, weight: .medium)
            button.toolTip = label + "  ⌘" + String(index + 1)
            addSubview(button)
            buttons.append(button)
        }
    }

    required init?(coder: NSCoder) { fatalError("Programmatic view") }

    func setEnabled(_ enabled: Bool, forSegment index: Int) {
        buttons[index].isEnabled = enabled
    }

    @objc private func selectCategory(_ sender: NSButton) {
        selectedSegment = sender.tag
        sendAction(action, to: target)
    }

    override func layout() {
        super.layout()
        let gap: CGFloat = 6
        let width = (bounds.width + gap) / CGFloat(buttons.count)
        for button in buttons {
            button.frame = NSRect(x: CGFloat(button.tag) * width, y: 0, width: width - gap, height: bounds.height)
            button.layer?.cornerRadius = bounds.height / 2
        }
        paint()
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        paint()
    }

    private func paint() {
        effectiveAppearance.performAsCurrentDrawingAppearance {
            for button in buttons {
                let selected = button.tag == selectedSegment
                button.setAccessibilityValue(selected ? 1 : 0)
                button.layer?.backgroundColor = NSColor.labelColor.withAlphaComponent(selected ? 0.19 : 0.055).cgColor
                button.layer?.borderWidth = selected ? 0.75 : 0
                button.layer?.borderColor = NSColor.labelColor.withAlphaComponent(0.16).cgColor
            }
        }
    }
}

private enum QuickCommand: Int {
    case open, terminal, pin, finder, parent, copy, copyFile, rename, quit, clear, all, other, handlers
    case clipCopy, clipPaste, clipPin, clipEdit, clipAdd, clipSaveCurrent, clipDelete, clipClear
    case filterAll, filterFiles, filterFolders, filterApps, filterRunning, filterClipboard
}

@MainActor final class QuickSearch: NSObject, NSTextFieldDelegate, NSWindowDelegate {
    static let shared = QuickSearch()
    private var hotKey: EventHotKeyRef?
    private var winEHotKey: EventHotKeyRef?
    private let panel = SearchPanel(contentRect: NSRect(x: 0, y: 0, width: 680, height: 56),
                                    styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    private var glassContainer: NSView?
    private var searchPillView: NSView!
    private var resultsCardView: NSView!
    private let searchIcon = NSImageView()
    private let field = NSTextField()
    private let rows = QuickRows()
    private let scroll = NSScrollView()
    private let filters = QuickCategories(labels: ["All", "Files", "Folders", "Apps", "Running", "Clipboard"])
    private let sort = NSPopUpButton()
    private let actions = NSButton(title: "Actions  ⌘K", target: nil, action: nil)
    private var inMenu = false
    private let detail = NSView()
    private let prompt = NSTextField(labelWithString: "")
    private var actionIndex: Int?
    private var loading = false
    private var dismissing = false
    private enum Layout {
        static let inset: CGFloat = 12
        static let gap: CGFloat = 8
        static let bar: CGFloat = 64
        static let header: CGFloat = 48
        static let row: CGFloat = 60
        static let tile: CGFloat = 120
        static let action: CGFloat = 32
    }
    private let card = NSView()
    private let divider = NSBox()
    private let caption = NSTextField(labelWithString: "")
    private let actionRows = QuickRows()
    private var tiles = false
    private var pinnedOnly = false
    private var strip: Bool { pinnedOnly && actionIndex == nil }
    private var grid: Bool { tiles && !strip }
    private var columns: Int { grid ? 4 : strip ? max(1, hits.count) : 1 }
    private var width: CGFloat = 780
    private var screenWidth: CGFloat = 780
    private var availableHeight: CGFloat = 440
    private var cellHeight: CGFloat { grid ? Layout.tile : strip ? 40 : Layout.row }
    private var spacing: CGFloat { grid || strip ? Layout.gap : 2 }
    private var cellWidth: CGFloat {
        if strip { return 154 }
        return (scroll.frame.width - CGFloat(columns - 1) * spacing) / CGFloat(columns)
    }
    private var lineCount: Int { (hits.count + columns - 1) / columns }
    private var contentHeight: CGFloat { max(0, CGFloat(lineCount) * (cellHeight + spacing) - spacing) }
    private var original = [QuickHit]()
    private var task: Task<Void, Never>?
    private var idleTask: Task<Void, Never>?
    private var hits = [QuickHit]()
    private var selection = 0
    private var anchor = NSPoint.zero

    private(set) var enabled = false
    private var handlerReady = false
    private var recording = false
    private var shortcut = ""
    private var scope: UInt8 = 7
    private var clipboardEnabled = false
    private var glassStyle: UInt8 = 0
    private var compactEmpty = true
    private var previewsEnabled = true
    private var winEEnabled = false
    private var thumbnailCache = [String: NSImage]()
    var registered: Bool { hotKey != nil }
    var launcherRegistered: Bool { winEHotKey != nil }

    private let keys: [UInt16: String] = [
        0:"A",1:"S",2:"D",3:"F",4:"H",5:"G",6:"Z",7:"X",8:"C",9:"V",11:"B",
        12:"Q",13:"W",14:"E",15:"R",16:"Y",17:"T",18:"1",19:"2",20:"3",21:"4",
        22:"6",23:"5",25:"9",26:"7",28:"8",29:"0",31:"O",32:"U",34:"I",35:"P",
        37:"L",38:"J",40:"K",45:"N",46:"M",49:"Space"
    ]
    private func combination(_ event: NSEvent) -> String? {
        let flags = event.modifierFlags
        guard let key = keys[event.keyCode],
              !flags.intersection([.command, .control, .option]).isEmpty else { return nil }
        return (flags.contains(.control) ? "⌃" : "") + (flags.contains(.option) ? "⌥" : "") +
            (flags.contains(.shift) ? "⇧" : "") + (flags.contains(.command) ? "⌘" : "") + key
    }

    private func reserve(_ value: String, id: UInt32 = 1) -> EventHotKeyRef? {
        guard handlerReady, let key = keys.first(where: { value.hasSuffix($0.value) }) else { return nil }
        var modifiers: UInt32 = 0
        for symbol in value.dropLast(key.value.count) {
            switch symbol {
            case "⌃": modifiers |= UInt32(controlKey)
            case "⌥": modifiers |= UInt32(optionKey)
            case "⇧": modifiers |= UInt32(shiftKey)
            case "⌘": modifiers |= UInt32(cmdKey)
            default: return nil
            }
        }
        guard modifiers & ~UInt32(shiftKey) != 0 else { return nil }
        var ref: EventHotKeyRef?
        let status = RegisterEventHotKey(UInt32(key.key), modifiers,
            EventHotKeyID(signature: signature, id: id), GetApplicationEventTarget(),
            UInt32(kEventHotKeyExclusive), &ref)
        return status == noErr ? ref : nil
    }

    func configure(_ active: Bool, _ value: String, _ filters: UInt8) {
        guard geteuid() != 0 else { return }
        if active != enabled || shortcut != value {
            if let hotKey { UnregisterEventHotKey(hotKey) }
            enabled = active
            shortcut = value
            hotKey = active ? reserve(value, id: 1) : nil
            if !active && panel.isVisible { dismissImmediate() }
        }
        if scope != filters {
            scope = filters
            if panel.isVisible { update(immediate: true) }
        }
    }

    func configureExtra(clipboard: Bool, limit: UInt32, style: UInt8, tiles: Bool, compact: Bool, previews: Bool, winE: Bool) {
        guard geteuid() != 0 else { return }
        let historyChanged = clipboardEnabled != clipboard
        clipboardEnabled = clipboard
        ClipboardStore.shared.enabled = clipboard
        ClipboardStore.shared.limit = Int(limit)
        if self.tiles != tiles || glassStyle != style || compactEmpty != compact || previewsEnabled != previews {
            self.tiles = tiles
            glassStyle = style
            compactEmpty = compact
            previewsEnabled = previews
            applyGlassAppearance()
            if panel.isVisible { render(animated: true) }
        }
        if winEEnabled != winE || (winE && winEHotKey == nil) {
            winEEnabled = winE
            if let winEHotKey { UnregisterEventHotKey(winEHotKey); self.winEHotKey = nil }
            if winE { winEHotKey = reserve("⌘E", id: 2) }
        }
        filters.setEnabled(clipboard, forSegment: 5)
        if !clipboard && isClipboardMode { filters.selectedSegment = 0 }
        if historyChanged && panel.isVisible && filters.selectedSegment == 0 {
            if !clipboard {
                original.removeAll(where: \.isClipboard)
                sortChanged()
            }
            update(immediate: !query.isEmpty)
        }
    }

    private var editor: NSPanel?
    private var monitor: Any?
    private var saveKey: (@convention(c) (UnsafePointer<CChar>) -> Void)?
    private var modifiers = [NSButton]()
    private let keyList = NSPopUpButton()
    private let feedback = NSTextField(labelWithString: "")
    private let symbols = ["⌃", "⌥", "⇧", "⌘"]

    private func display(_ value: String) {
        for button in modifiers { button.state = value.contains(button.title) ? .on : .off }
        keyList.selectItem(withTitle: String(value.drop(while: { symbols.contains(String($0)) })))
        changed()
    }

    private var proposed: String {
        modifiers.filter { $0.state == .on }.map(\.title).joined() + (keyList.titleOfSelectedItem ?? "")
    }

    @objc private func changed() {
        feedback.textColor = .secondaryLabelColor
        feedback.stringValue = "New shortcut   \(proposed)"
    }

    @objc private func resetKey() { display("⌃⌥Space") }
    @objc private func cancelKey() { editor?.close() }

    @objc private func applyKey() {
        let value = proposed
        if value == shortcut && registered { cancelKey(); return }
        guard let candidate = reserve(value, id: 1) else {
            feedback.textColor = .systemRed
            feedback.stringValue = value.contains(where: { "⌃⌥⌘".contains($0) })
                ? "\(value) is unavailable. Try another combination."
                : "Choose Control, Option or Command."
            return
        }
        if let hotKey { UnregisterEventHotKey(hotKey) }
        if !enabled { UnregisterEventHotKey(candidate) }
        hotKey = enabled ? candidate : nil
        shortcut = value
        value.withCString { saveKey?($0) }
        cancelKey()
    }

    func windowWillClose(_ notification: Notification) {
        guard notification.object as? NSPanel === editor else { return }
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
        saveKey = nil
        recording = false
        editor = nil
    }

    func record(_ save: @escaping @convention(c) (UnsafePointer<CChar>) -> Void) {
        guard geteuid() != 0 else { return }
        if let editor { editor.makeKeyAndOrderFront(nil); return }
        let dialog = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 460, height: 208),
                             styleMask: [.titled, .closable], backing: .buffered, defer: false)
        editor = dialog
        dialog.isReleasedWhenClosed = false
        dialog.title = "Quick Search shortcut"
        dialog.delegate = self
        dialog.level = .floating
        dialog.hidesOnDeactivate = false
        let content = dialog.contentView!
        let prompt = NSTextField(labelWithString: "Press a shortcut or choose the keys below.")
        prompt.font = .systemFont(ofSize: 15, weight: .medium)
        prompt.frame = NSRect(x: 22, y: 161, width: 420, height: 24)
        content.addSubview(prompt)
        modifiers = zip(symbols, ["Control", "Option", "Shift", "Command"]).enumerated().map { index, pair in
            let button = NSButton(title: pair.0, target: self, action: #selector(changed))
            button.setButtonType(.pushOnPushOff)
            button.bezelStyle = .regularSquare
            button.font = .systemFont(ofSize: 18)
            button.toolTip = pair.1
            button.setAccessibilityLabel(pair.1)
            button.frame = NSRect(x: CGFloat(24 + 66 * index), y: 108, width: 60, height: 36)
            content.addSubview(button)
            return button
        }
        keyList.removeAllItems()
        keyList.addItems(withTitles: ["Space"] + keys.values.filter { $0 != "Space" }.sorted())
        keyList.frame = NSRect(x: 296, y: 110, width: 140, height: 30)
        keyList.target = self
        keyList.action = #selector(changed)
        content.addSubview(keyList)
        feedback.frame = NSRect(x: 22, y: 72, width: 420, height: 24)
        content.addSubview(feedback)
        for (name, x, action) in [("Use Default", 16, #selector(resetKey)), ("Cancel", 224, #selector(cancelKey)), ("Save", 334, #selector(applyKey))] {
            let button = NSButton(title: name, target: self, action: action)
            button.frame = NSRect(x: CGFloat(x), y: 16, width: name == "Use Default" ? 130 : 110, height: 34)
            if name == "Save" { button.keyEquivalent = "\r" }
            if name == "Cancel" { button.keyEquivalent = "\u{1b}" }
            content.addSubview(button)
        }
        display(shortcut)
        recording = true
        saveKey = save
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let self, self.editor?.isKeyWindow == true,
                  let value = self.combination(event) else { return event }
            self.display(value)
            return nil
        }
        dialog.center()
        NSApp.activate(ignoringOtherApps: true)
        dialog.makeKeyAndOrderFront(nil)
    }

    private func makeGlassView(cornerRadius: CGFloat) -> NSView {
        if #available(macOS 26.0, *) {
            let glass = NSGlassEffectView(frame: .zero)
            glass.cornerRadius = cornerRadius
            glass.wantsLayer = true
            glass.layer?.cornerRadius = cornerRadius
            glass.layer?.masksToBounds = true
            let rim = CAGradientLayer()
            rim.name = "LiquidRim"
            rim.colors = [
                NSColor.white.withAlphaComponent(0.32).cgColor,
                NSColor.white.withAlphaComponent(0.06).cgColor,
                NSColor.clear.cgColor
            ]
            rim.locations = [0, 0.25, 1]
            rim.startPoint = CGPoint(x: 0.5, y: 1)
            rim.endPoint = CGPoint(x: 0.5, y: 0)
            glass.layer?.addSublayer(rim)
            return glass
        } else {
            let ve = NSVisualEffectView(frame: .zero)
            ve.material = .hudWindow
            ve.state = .active
            ve.wantsLayer = true
            ve.layer?.cornerRadius = cornerRadius
            ve.layer?.masksToBounds = true
            ve.layer?.borderWidth = 0.85
            return ve
        }
    }

    private func updateGlassRim(_ view: NSView, bounds: NSRect) {
        if let rim = view.layer?.sublayers?.first(where: { $0.name == "LiquidRim" }) as? CAGradientLayer {
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            rim.frame = bounds
            CATransaction.commit()
        }
    }

    func install() {
        guard geteuid() != 0 else { return }
        var type = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        let status = InstallEventHandler(GetApplicationEventTarget(), { _, event, _ in
            var id = EventHotKeyID()
            guard GetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
                                    nil, MemoryLayout<EventHotKeyID>.size, nil, &id) == noErr,
                  id.signature == signature else { return OSStatus(eventNotHandledErr) }
            let hotKeyId = id.id
            Task { @MainActor in
                if hotKeyId == 2 {
                    guard QuickSearch.shared.winEEnabled else { return }
                    deliver("home", .activate)
                } else {
                    QuickSearch.shared.toggle()
                }
            }
            return noErr
        }, 1, &type, nil, nil)
        handlerReady = status == noErr
        if winEEnabled { winEHotKey = reserve("⌘E", id: 2) }
        ClipboardStore.shared.startMonitoring()

        NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            if self.panel.isKeyWindow, !self.inMenu, self.handle(event) { return nil }
            if self.winEEnabled, !self.recording, self.combination(event) == "⌘E", !event.isARepeat {
                Task { @MainActor in deliver("home", .activate) }
                return nil
            }
            guard self.registered, !self.recording, self.combination(event) == self.shortcut else { return event }
            if !event.isARepeat { Task { @MainActor in self.toggle() } }
            return nil
        }

        panel.title = "Marke Quick Search"
        panel.level = .floating
        panel.isFloatingPanel = true
        panel.hidesOnDeactivate = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.delegate = self

        let surface = NSView(frame: panel.contentView!.bounds)
        surface.wantsLayer = true
        surface.layer?.backgroundColor = NSColor.clear.cgColor
        panel.contentView = surface

        searchPillView = makeGlassView(cornerRadius: 28)
        resultsCardView = makeGlassView(cornerRadius: 22)

        surface.addSubview(searchPillView)
        card.wantsLayer = true
        card.layer?.masksToBounds = true
        surface.addSubview(card)
        card.addSubview(resultsCardView)
        divider.boxType = .separator
        caption.textColor = .secondaryLabelColor
        caption.font = .systemFont(ofSize: 13, weight: .medium)

        let icon = searchIcon
        icon.image = NSImage(systemSymbolName: "magnifyingglass", accessibilityDescription: "Marke")
        icon.contentTintColor = .secondaryLabelColor
        icon.symbolConfiguration = .init(pointSize: 19, weight: .medium)

        field.font = .systemFont(ofSize: 21, weight: .regular)
        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.delegate = self
        field.setAccessibilityLabel("Search Marke")
        field.placeholderString = "Search or Ask"

        filters.target = self
        filters.action = #selector(refresh)
        filters.selectedSegment = 0
        filters.setAccessibilityLabel("Search categories")

        sort.addItems(withTitles: ["Best match", "Name", "Path", "Kind"])
        sort.target = self
        sort.action = #selector(sortChanged)
        sort.isHidden = true

        prompt.textColor = .secondaryLabelColor
        prompt.alignment = .right
        prompt.font = .systemFont(ofSize: 12.5)
        scroll.wantsLayer = true
        actions.title = ""
        actions.image = NSImage(systemSymbolName: "ellipsis.circle", accessibilityDescription: "Actions")
        actions.isBordered = false
        actions.setButtonType(.momentaryPushIn)
        actions.toolTip = "Actions  ⌘K"
        detail.wantsLayer = true
        detail.layer?.cornerRadius = 16
        detail.layer?.masksToBounds = true
        detail.layer?.borderWidth = 0.5
        actions.target = self
        actions.action = #selector(showActions)

        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.scrollerStyle = .overlay
        scroll.documentView = rows
        scroll.autohidesScrollers = true
        for view in [icon, field, sort, actions, prompt] as [NSView] { surface.addSubview(view) }
        for view in [filters, divider, caption, scroll, detail] as [NSView] { card.addSubview(view) }
        icon.frame = NSRect(x: 20, y: 0, width: 26, height: 26)
        applyGlassAppearance()
        resize(animated: false)
        for name in [NSWorkspace.didLaunchApplicationNotification, NSWorkspace.didTerminateApplicationNotification] {
            NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(appsChanged),
                name: name, object: nil)
        }
    }

    private func applyGlassAppearance() {
        let isDark = panel.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        let pillRadius: CGFloat = glassStyle == 1 ? 18 : Layout.bar / 2
        let cardRadius: CGFloat = glassStyle == 1 ? 16 : 22

        guard searchPillView != nil else { return }
        card.layer?.cornerRadius = cardRadius
        searchPillView.layer?.cornerRadius = pillRadius
        resultsCardView.layer?.cornerRadius = cardRadius
        if #available(macOS 26.0, *) {
            (searchPillView as? NSGlassEffectView)?.cornerRadius = pillRadius
            (resultsCardView as? NSGlassEffectView)?.cornerRadius = cardRadius
            (searchPillView as? NSGlassEffectView)?.tintColor = NSColor.white.withAlphaComponent(isDark ? 0.05 : 0.14)
            (resultsCardView as? NSGlassEffectView)?.tintColor = NSColor.white.withAlphaComponent(isDark ? 0.04 : 0.12)
        } else {
            (searchPillView as? NSVisualEffectView)?.material = glassStyle == 2 ? .popover : .hudWindow
            (resultsCardView as? NSVisualEffectView)?.material = glassStyle == 1 ? .hudWindow : .popover
            searchPillView.layer?.cornerRadius = pillRadius
            resultsCardView.layer?.cornerRadius = cardRadius
            let border = isDark ? NSColor.white.withAlphaComponent(0.18).cgColor : NSColor.black.withAlphaComponent(0.12).cgColor
            searchPillView.layer?.borderColor = border
            resultsCardView.layer?.borderColor = border
        }

        panel.effectiveAppearance.performAsCurrentDrawingAppearance {
            detail.layer?.backgroundColor = NSColor.labelColor.withAlphaComponent(isDark ? 0.04 : 0.035).cgColor
            detail.layer?.borderColor = NSColor.separatorColor.withAlphaComponent(0.35).cgColor
        }
    }

    @objc private func appsChanged() {
        guard panel.isVisible else { return }
        if filters.selectedSegment == 4 { update(immediate: true) }
        else if actionIndex == nil { render(animated: false) }
    }

    private var query: String { field.stringValue.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var recent: Bool { query.isEmpty && filters.selectedSegment != 4 && filters.selectedSegment != 5 }
    private var isClipboardMode: Bool { filters.selectedSegment == 5 }
    private var history: QuickHistory { QuickHistory(defaults: .standard) }
    private var clipboardActions: Bool {
        isClipboardMode || (hits.indices.contains(selection) && hits[selection].isClipboard)
    }

    private func clipboardHits(_ value: String, filter: Int) -> [QuickHit] {
        guard clipboardEnabled, filter == 0 || filter == 5 else { return [] }
        let entries = ClipboardStore.shared.search(value)
        return entries.prefix(filter == 5 ? entries.count : 5).map {
            QuickHit(path: "clipboard://\($0.id.uuidString)", folder: false, clipboard: $0)
        }
    }

    private var pins: QuickPins { QuickPins(defaults: .standard) }

    private func schedulePins() {
        idleTask?.cancel()
        guard compactEmpty, query.isEmpty, filters.selectedSegment == 0 else { return }
        idleTask = Task {
            try? await Task.sleep(for: .seconds(4))
            guard !Task.isCancelled, panel.isVisible, query.isEmpty, hits.isEmpty else { return }
            if !pins.paths.isEmpty { update(immediate: true, onlyPins: true) }
        }
    }

    func toggle() {
        guard enabled, !recording else { return }
        if panel.isVisible && !dismissing { dismissAnimated(); return }
        guard let screen = NSScreen.screens.first(where: { $0.frame.contains(NSEvent.mouseLocation) }) ?? NSScreen.main else { return }
        dismissing = false
        let frame = screen.visibleFrame
        screenWidth = frame.width - 24
        let height = min(frame.height - 24, 536)
        availableHeight = height - Layout.bar - Layout.inset
        anchor = NSPoint(x: frame.midX, y: floor(frame.midY + height / 2))
        pinnedOnly = false
        loading = false
        applyGlassAppearance()
        field.stringValue = ""
        filters.selectedSegment = 0
        sort.selectItem(at: 0)
        selection = 0
        original = clipboardHits("", filter: 0)
        hits = original
        render(animated: false)

        panel.alphaValue = 1
        panel.makeKeyAndOrderFront(nil)
        panel.makeFirstResponder(field)
        reveal(panel.contentView!, x: 0, y: 10)
        if !compactEmpty || !hits.isEmpty { update(immediate: true) } else { schedulePins() }
    }

    func dismissImmediate() {
        dismissing = false
        idleTask?.cancel()
        task?.cancel()
        panel.orderOut(nil)
        panel.alphaValue = 1
    }

    func dismissAnimated() {
        guard panel.isVisible, !dismissing else { return }
        dismissing = true
        idleTask?.cancel()
        task?.cancel()
        if NSWorkspace.shared.accessibilityDisplayShouldReduceMotion { dismissImmediate(); return }
        var endFrame = panel.frame
        endFrame.origin.y += 10
        NSAnimationContext.runAnimationGroup({ ctx in
            ctx.duration = 0.16
            ctx.timingFunction = CAMediaTimingFunction(controlPoints: 0.4, 0.0, 1.0, 1.0)
            panel.animator().alphaValue = 0
            panel.animator().setFrame(endFrame, display: true)
        }, completionHandler: { [weak self] in
            Task { @MainActor in
                guard let self, self.dismissing else { return }
                self.dismissing = false
                self.panel.orderOut(nil)
                self.panel.alphaValue = 1
            }
        })
    }

    func windowDidResignKey(_ notification: Notification) {
        if panel.isVisible && !inMenu { dismissAnimated() }
    }

    @objc private func refresh() {
        update(immediate: true)
        if panel.firstResponder !== field.currentEditor() { panel.makeFirstResponder(field) }
    }

    func controlTextDidChange(_ obj: Notification) {
        idleTask?.cancel()
        update(immediate: false)
    }

    func control(_ control: NSControl, textView: NSTextView, doCommandBy command: Selector) -> Bool {
        switch command {
        case #selector(NSResponder.cancelOperation(_:)): dismissAnimated()
        case #selector(NSResponder.moveUp(_:)), #selector(NSResponder.moveDown(_:)):
            if !hits.isEmpty {
                if pinnedOnly { update(immediate: true); return true }
                let up = command == #selector(NSResponder.moveUp(_:))
                let target = selection + (up ? -columns : columns)
                selection = target < 0 ? min(hits.count - 1, (lineCount - 1) * columns + selection)
                    : target >= hits.count ? (selection / columns == lineCount - 1 ? selection % columns : hits.count - 1)
                    : target
                highlight()
            } else if query.isEmpty {
                update(immediate: true)
            }
        case #selector(NSResponder.moveRight(_:)), #selector(NSResponder.moveLeft(_:)):
            guard !hits.isEmpty, textView.selectedRange() == NSRange(location: (textView.string as NSString).length, length: 0) else { return false }
            let right = command == #selector(NSResponder.moveRight(_:))
            if grid || pinnedOnly {
                if !right && selection == 0 { return false }
                selection = (selection + (right ? 1 : -1) + hits.count) % hits.count
                highlight()
            } else if right { toggleDetail() }
            else { return false }
        case #selector(NSResponder.insertNewline(_:)): submit([])
        default: return false
        }
        return true
    }

    func handle(_ event: NSEvent) -> Bool {
        let flags = event.modifierFlags.intersection([.command, .shift, .option, .control])
        if flags.isEmpty && !hits.isEmpty {
            if event.keyCode == kVK_Tab {
                if !event.isARepeat { toggleDetail() }
                return true
            }
            if let index = actionIndex {
                switch Int(event.keyCode) {
                case kVK_LeftArrow:
                    toggleDetail()
                    return true
                case kVK_UpArrow, kVK_DownArrow:
                    let count = actionButtons.count
                    actionIndex = (index + (event.keyCode == kVK_UpArrow ? -1 : 1) + count) % count
                    updateActionFocus()
                    return true
                case kVK_Return, kVK_ANSI_KeypadEnter:
                    if !event.isARepeat, actionButtons.indices.contains(index) { detailAction(actionButtons[index]) }
                    return true
                case kVK_Escape:
                    toggleDetail()
                    return true
                default: break
                }
            }
        }
        if event.keyCode == kVK_Return || event.keyCode == kVK_ANSI_KeypadEnter {
            if !event.isARepeat { submit(flags) }
            return true
        }
        guard let key = combination(event) else { return false }

        if let editor = field.currentEditor() as? NSTextView {
            switch key {
            case "⌘A": editor.selectAll(nil); return true
            case "⌘C": editor.copy(nil); return true
            case "⌘V": editor.paste(nil); return true
            case "⌘X": editor.cut(nil); return true
            case "⌘Z": editor.undoManager?.undo(); return true
            case "⇧⌘Z": editor.undoManager?.redo(); return true
            default: break
            }
        }

        switch key {
        case "⌘K": if !event.isARepeat { showActions() }
        case "⌘O": submit([])
        case "⇧⌘O": if !event.isARepeat { openWith() }
        case "⌘T": if !clipboardActions && !event.isARepeat { perform(.terminal) } else { return false }
        case "⌘D": perform(.parent)
        case "⇧⌘C": perform(.copy)
        case "⌥⌘C": if !event.isARepeat { perform(.copyFile) }
        case "⌘R": if !event.isARepeat { perform(.rename) }
        case "⌥⌘Q": if !event.isARepeat { perform(.quit) }
        case "⌘N": if clipboardActions && !event.isARepeat { perform(.clipAdd) } else { return false }
        case "⌘S": if clipboardActions && !event.isARepeat { perform(.clipSaveCurrent) } else { return false }
        case "⌘P":
            if !event.isARepeat { perform(clipboardActions ? .clipPin : .pin) } else { return false }
        case "⌘E": if clipboardActions && !event.isARepeat { perform(.clipEdit) } else { return false }
        case "⌘1","⌘2","⌘3","⌘4","⌘5":
            filters.selectedSegment = Int(String(key.suffix(1)))! - 1
            refresh()
        case "⌘6":
            if clipboardEnabled {
                filters.selectedSegment = 5
                refresh()
            } else { return false }
        default: return false
        }
        return true
    }

    private func submit(_ flags: NSEvent.ModifierFlags) {
        if clipboardActions && (isClipboardMode || !flags.contains(.command)) {
            if hits.indices.contains(selection) {
                perform(flags.contains(.shift) ? .clipPaste : .clipCopy)
            }
            return
        }
        if flags.contains(.command) || hits.isEmpty {
            let value = query
            guard !value.isEmpty else { return }
            dismissAnimated()
            deliver(value, .search)
        } else {
            perform(flags.contains(.option) ? .finder : .open)
        }
    }

    private func update(immediate: Bool = false, onlyPins: Bool = false) {
        idleTask?.cancel()
        task?.cancel()
        let value = query
        let filter = filters.selectedSegment
        let mask = scope
        let paths = history.paths
        let active = runningApps.compactMap { $0.bundleURL?.path }

        if !value.isEmpty && hits.contains(where: \.isClipboard) {
            original = []
            hits = []
            render()
        }
        if value.isEmpty && filter == 0 && compactEmpty && !immediate && clipboardHits("", filter: filter).isEmpty {
            pinnedOnly = false
            loading = false
            original = []
            hits = []
            render(animated: true)
            schedulePins()
            return
        }

        loading = true
        task = Task {
            do {
                var items = [QuickHit]()
                if filter == 5 {
                    items = clipboardHits(value, filter: filter)
                } else if filter == 4 {
                    items = active.map { QuickHit(path: $0, folder: true) }.filter {
                        value.isEmpty || $0.url.lastPathComponent.localizedCaseInsensitiveContains(value)
                    }
                } else if value.isEmpty {
                    let pinnedPaths = pins.paths
                    let pinnedHits = await Task.detached {
                        pinnedPaths.compactMap { path -> QuickHit? in
                            guard quickAllowed(path) else { return nil }
                            var directory: ObjCBool = false
                            guard FileManager.default.fileExists(atPath: path, isDirectory: &directory) else { return nil }
                            return QuickHit(path: path, folder: directory.boolValue)
                        }
                    }.value
                    if onlyPins {
                        try Task.checkCancellation()
                        loading = false
                        pinnedOnly = true
                        original = pinnedHits.filter { $0.matches(filter, mask) }
                        sortChanged()
                        return
                    }
                    let historyHits = await Task.detached {
                        paths.compactMap { path -> QuickHit? in
                            guard quickAllowed(path) else { return nil }
                            var directory: ObjCBool = false
                            guard FileManager.default.fileExists(atPath: path, isDirectory: &directory) else { return nil }
                            return QuickHit(path: path, folder: directory.boolValue)
                        }
                    }.value
                    let recentHits = await Task.detached { QuickHit.recentUserFiles(limit: 10) }.value
                    items = pinnedHits + historyHits + recentHits
                } else {
                    if !immediate {
                        try await Task.sleep(for: .milliseconds(160))
                    }
                    var searchScope = mask
                    if filter == 1 { searchScope &= 5 }
                    if filter == 2 { searchScope = (mask & 6) | 8 }
                    if filter == 3 { searchScope = (mask & 6) | 16 }
                    let matches = try await Results.shared.search(value, scope: searchScope)
                    items = matches.map { QuickHit(path: $0.path, folder: $0.folder) }
                    if (filter == 0 || filter == 3) && mask & 2 != 0 {
                        let apps = await Task.detached { QuickHit.installed(matching: value) }.value
                        items += apps
                    }
                }
                try Task.checkCancellation()
                if filter == 0 { items += clipboardHits(value, filter: filter) }
                var seen = Set<String>()
                loading = false
                pinnedOnly = false
                original = items.filter { $0.matches(filter, mask) && seen.insert($0.path).inserted }
                sortChanged()
            } catch {
                if !Task.isCancelled {
                    loading = false
                    pinnedOnly = false
                    original = clipboardHits(value, filter: filter)
                    sortChanged()
                }
            }
        }
    }

    private func rankPriority(_ hit: QuickHit) -> Int {
        let name = hit.column(1).lowercased()
        if name.hasPrefix("screenshot") || name.hasPrefix("screen shot") { return 0 }
        if hit.app { return 1 }
        if hit.folder { return 2 }
        return 3
    }

    @objc private func sortChanged() {
        hits = original
        if sort.indexOfSelectedItem != 0 {
            let column = sort.indexOfSelectedItem
            hits.sort { $0.column(column).localizedStandardCompare($1.column(column)) == .orderedAscending }
        } else if !isClipboardMode && !pinnedOnly {
            let clips = hits.filter(\.isClipboard)
            hits.removeAll(where: \.isClipboard)
            hits.sort { rankPriority($0) < rankPriority($1) }
            hits.insert(contentsOf: clips, at: query.isEmpty ? 0 : min(3, hits.count))
        }
        selection = 0
        render(animated: true)
    }

    private func reveal(_ view: NSView, x: CGFloat, y: CGFloat, scaleX: CGFloat = 1) {
        guard !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion else { return }
        let slide = CABasicAnimation(keyPath: "transform")
        slide.fromValue = CATransform3DScale(CATransform3DMakeTranslation(x, y, 0), scaleX, 1, 1)
        slide.toValue = CATransform3DIdentity
        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = scaleX == 1 ? 0 : 0.8
        fade.toValue = 1
        let group = CAAnimationGroup()
        group.animations = [slide, fade]
        group.duration = 0.24
        group.preferredFrameRateRange = CAFrameRateRange(minimum: 30, maximum: 30, preferred: 30)
        group.timingFunction = CAMediaTimingFunction(controlPoints: 0.22, 0.85, 0.32, 1)
        view.layer?.add(group, forKey: "reveal")
    }

    private func toggleDetail() {
        actionIndex = actionIndex == nil ? 0 : nil
        if grid && !pinnedOnly {
            resize(animated: true)
            highlight()
        } else {
            rebuild(animated: true)
        }
        if actionIndex != nil {
            reveal(detail, x: detail.frame.midX > width / 2 ? 28 : -28, y: 0)
        } else if tiles {
            reveal(scroll, x: 0, y: 6)
        }
    }

    private func render(animated: Bool = true) {
        actionIndex = nil
        rebuild(animated: animated)
    }

    private func rebuild(animated: Bool) {
        rows.subviews.forEach { $0.removeFromSuperview() }
        resize(animated: animated)
        let active = Set(runningApps.compactMap { $0.bundleURL?.path })
        for (i, hit) in hits.enumerated() { append(hit, i, active.contains(hit.path)) }
        highlight()
    }

    private func resize(animated: Bool = true) {
        let expanded = actionIndex != nil
        let visible = !hits.isEmpty || (!pinnedOnly && (!query.isEmpty || filters.selectedSegment != 0))
        let pad = Layout.inset
        let header = strip ? 0 : Layout.header
        let wasHidden = card.isHidden
        let previousWidth = width
        width = min(screenWidth, expanded && !tiles ? 864 : tiles ? 704 : 604)
        let capacity = max(1, floor((availableHeight - header - pad * 2 + spacing) / (cellHeight + spacing)))
        let body = min(max(1, CGFloat(lineCount)), capacity) * (cellHeight + spacing) - spacing
        let naturalHeight = header + pad * 2 + body
        let list = visible ? min(availableHeight, expanded ? max(444, naturalHeight) : naturalHeight) : 0
        let height = Layout.bar + (visible ? pad + list : 0)
        panel.setFrame(NSRect(x: floor(anchor.x - width / 2), y: anchor.y - height,
                              width: width, height: height), display: false)
        let mid = height - Layout.bar / 2
        searchPillView.frame = NSRect(x: 0, y: height - Layout.bar, width: width, height: Layout.bar)
        searchIcon.setFrameOrigin(NSPoint(x: 22, y: mid - 13))
        field.frame = NSRect(x: 58, y: mid - 14, width: width - (hits.isEmpty ? 120 : 234), height: 30)
        actions.frame = NSRect(x: width - 52, y: mid - 15, width: 34, height: 30)
        prompt.frame = NSRect(x: width - 170, y: mid - 9, width: 110, height: 18)
        updateGlassRim(searchPillView, bounds: searchPillView.bounds)
        card.isHidden = !visible
        detail.isHidden = !expanded
        guard visible else { return }
        card.frame = NSRect(x: 0, y: 0, width: width, height: list)
        resultsCardView.frame = card.bounds
        updateGlassRim(resultsCardView, bounds: card.bounds)
        filters.isHidden = strip
        divider.isHidden = strip
        filters.frame = NSRect(x: pad, y: list - pad - 30, width: width - 2 * pad, height: 30)
        divider.frame = NSRect(x: pad, y: list - header, width: width - 2 * pad, height: 1)
        caption.isHidden = !strip && !hits.isEmpty
        caption.stringValue = strip ? "Pinned" : "No results"
        caption.alignment = strip ? .left : .center
        caption.frame = NSRect(x: pad + 4, y: (list - header) / 2 - 9, width: strip ? 58 : width - 2 * pad - 8, height: 18)
        let detailWidth = min(tiles ? 324 : 388, floor(width / 2) - pad * 2)
        let left = pad + (strip ? 64 : 0)
        let right = expanded && !tiles ? detailWidth + pad : 0
        let viewport = list - header - pad * 2
        scroll.frame = NSRect(x: left, y: pad, width: width - left - pad - right, height: viewport)
        scroll.isHidden = hits.isEmpty
        scroll.hasHorizontalScroller = strip
        scroll.hasVerticalScroller = !strip
        let documentWidth = strip ? max(scroll.frame.width, CGFloat(columns) * (cellWidth + spacing) - spacing) : scroll.frame.width
        rows.frame = NSRect(x: 0, y: 0, width: documentWidth, height: contentHeight)
        let onLeft = grid && selection % columns >= columns / 2
        detail.frame = NSRect(x: onLeft ? pad : width - pad - detailWidth, y: pad, width: detailWidth, height: viewport)
        panel.effectiveAppearance.performAsCurrentDrawingAppearance {
            detail.layer?.backgroundColor = tiles ? NSColor.windowBackgroundColor.withAlphaComponent(0.98).cgColor
                : NSColor.labelColor.withAlphaComponent(0.05).cgColor
        }
        if animated && wasHidden { reveal(card, x: 0, y: 16) }
        if animated && previousWidth != width {
            reveal(searchPillView, x: 0, y: 0, scaleX: previousWidth / width)
            reveal(card, x: 0, y: 0, scaleX: previousWidth / width)
        }
    }

    private func isMediaFile(_ hit: QuickHit) -> Bool {
        guard !hit.folder, !hit.isClipboard,
              let type = UTType(filenameExtension: hit.url.pathExtension) else { return false }
        return type.conforms(to: .image) || type.conforms(to: .movie) || type.conforms(to: .video)
    }

    private func loadThumbnail(for hit: QuickHit, into imageView: NSImageView, size: CGSize) {
        guard previewsEnabled, isMediaFile(hit) else { return }
        let key = "\(hit.path)#\(Int(size.width))x\(Int(size.height))"
        if let cached = thumbnailCache[key] {
            imageView.image = cached
            return
        }
        let url = hit.url
        let scale = panel.backingScaleFactor
        let req = QLThumbnailGenerator.Request(fileAt: url, size: size, scale: scale, representationTypes: .thumbnail)
        QLThumbnailGenerator.shared.generateBestRepresentation(for: req) { [weak self, weak imageView] rep, _ in
            guard let rep else { return }
            let img = rep.nsImage
            Task { @MainActor in
                guard let self, let imageView else { return }
                if self.thumbnailCache.count > 120 { self.thumbnailCache.removeAll() }
                self.thumbnailCache[key] = img
                imageView.image = img
            }
        }
    }

    private func resultIcon(_ hit: QuickHit) -> NSImage {
        if let clip = hit.clipboard {
            if clip.kind == .image, let thumb = ClipboardStore.shared.image(for: clip) {
                return thumb
            }
            let symbol: String
            switch clip.kind {
            case .text: symbol = clip.pinned ? "pin.fill" : "doc.text"
            case .link: symbol = "link"
            case .image: symbol = "photo"
            case .file: symbol = "doc.on.doc"
            }
            return NSImage(systemSymbolName: symbol, accessibilityDescription: clip.kind.rawValue)
                ?? NSWorkspace.shared.icon(for: .text)
        }
        let workspace = NSWorkspace.shared
        if hit.folder && !hit.app { return workspace.icon(for: .folder) }
        if !hit.folder, let type = UTType(filenameExtension: hit.url.pathExtension) {
            return workspace.icon(for: type)
        }
        return workspace.icon(forFile: hit.path)
    }

    private func append(_ hit: QuickHit, _ index: Int, _ running: Bool) {
        let button = QuickRow(title: "", target: self, action: #selector(choose(_:)))
        button.stripe.wantsLayer = true
        button.stripe.layer?.backgroundColor = NSColor.controlAccentColor.cgColor
        button.stripe.layer?.cornerRadius = 2
        button.addSubview(button.stripe)
        button.context = { [weak self] in self?.contextMenu(index) }
        button.tag = index
        button.isBordered = false
        button.wantsLayer = true
        button.layer?.cornerRadius = 11
        button.toolTip = hit.isClipboard ? hit.clipboard?.text : hit.path
        button.setAccessibilityLabel(hit.column(1))
        let icon = NSImageView(image: resultIcon(hit))
        icon.imageScaling = .scaleProportionallyUpOrDown
        icon.wantsLayer = true
        icon.layer?.cornerRadius = 6
        icon.layer?.masksToBounds = true
        let w = cellWidth
        let pad = Layout.inset
        let side: CGFloat = strip ? 26 : 40
        icon.frame = grid ? NSRect(x: pad, y: 8, width: w - 2 * pad, height: 64)
            : NSRect(x: pad, y: (cellHeight - side) / 2, width: side, height: side)
        button.addSubview(icon)
        loadThumbnail(for: hit, into: icon, size: icon.frame.size)
        let path = hit.isClipboard ? hit.column(2) : (hit.column(2) as NSString).abbreviatingWithTildeInPath
        let title = hit.app ? hit.url.deletingPathExtension().lastPathComponent : hit.column(1)
        let subtitle = (hit.isClipboard ? "Clipboard · " : "") + (grid ? hit.column(3) : path)
        for (i, text) in (strip ? [title] : [title, subtitle]).enumerated() {
            let label = NSTextField(labelWithString: text)
            label.font = .systemFont(ofSize: i == 0 ? (grid || strip ? 13 : 15) : 12, weight: i == 0 ? .medium : .regular)
            label.textColor = i == 0 ? .labelColor : .secondaryLabelColor
            label.lineBreakMode = .byTruncatingMiddle
            label.alignment = grid ? .center : .natural
            let x = grid ? Layout.gap : icon.frame.maxX + Layout.gap
            let y: CGFloat = grid ? (i == 0 ? 78 : 96) : strip ? 12 : (i == 0 ? 10 : 32)
            label.frame = NSRect(x: x, y: y, width: w - x - (grid ? Layout.gap : pad), height: 19)
            button.addSubview(label)
        }
        let isPinnedItem = (hit.clipboard?.pinned == true) || (!hit.isClipboard && pins.isPinned(hit.path))
        if !strip && (running || isPinnedItem) {
            let dot = NSView(frame: NSRect(x: icon.frame.maxX - 8, y: icon.frame.maxY - 8, width: 8, height: 8))
            dot.wantsLayer = true
            dot.layer?.cornerRadius = 4
            dot.layer?.backgroundColor = (isPinnedItem ? NSColor.systemOrange : NSColor.systemGreen).cgColor
            button.addSubview(dot)
        }
        button.frame = NSRect(x: CGFloat(index % columns) * (w + spacing),
            y: CGFloat(index / columns) * (cellHeight + spacing), width: w, height: cellHeight)
        rows.addSubview(button)
    }

    private func highlight() {
        for row in rows.subviews {
            let active = row.tag == selection
            let fill: CGFloat = active ? 0.13 : grid || strip ? 0.045 : 0
            row.layer?.backgroundColor = NSColor.labelColor.withAlphaComponent(fill).cgColor
            row.layer?.borderWidth = active ? 1 : 0
            row.layer?.borderColor = NSColor.controlAccentColor.withAlphaComponent(0.65).cgColor
            (row as? QuickRow)?.stripe.isHidden = !active || grid || strip
            if active { row.scrollToVisible(row.bounds) }
        }
        prompt.stringValue = hits.isEmpty ? "" : actionIndex != nil ? "Esc to return" : clipboardActions ? "↩ Copy · Tab for actions" : "Tab for actions"
        showDetail()
    }

    private func showDetail() {
        actionRows.subviews.forEach { $0.removeFromSuperview() }
        detail.subviews.forEach { $0.removeFromSuperview() }
        if detail.isHidden { return }
        let w = detail.bounds.width
        let h = detail.bounds.height
        func label(_ value: String, _ y: CGFloat, _ size: CGFloat, _ strong: Bool = false) {
            let view = NSTextField(labelWithString: value)
            view.alignment = .center
            view.lineBreakMode = .byTruncatingMiddle
            view.font = .systemFont(ofSize: size, weight: strong ? .semibold : .regular)
            view.textColor = strong ? .labelColor : .secondaryLabelColor
            view.frame = NSRect(x: 14, y: y, width: w - 28, height: size + 7)
            view.toolTip = value
            detail.addSubview(view)
        }
        guard hits.indices.contains(selection) else { return }
        let hit = hits[selection]
        if let clip = hit.clipboard {
            showClipboardDetail(clip, w: w, h: h)
            return
        }
        let app = running(hit)
        let isMedia = previewsEnabled && isMediaFile(hit)
        let icon = NSImageView(image: resultIcon(hit))
        icon.imageScaling = .scaleProportionallyUpOrDown
        icon.wantsLayer = true
        icon.layer?.cornerRadius = isMedia ? 10 : 0
        icon.layer?.masksToBounds = isMedia
        let size = isMedia ? min(136, max(48, h - 114 - 4 * Layout.action))
            : min(88, max(36, h - 114 - 6 * Layout.action))
        let iconW = isMedia ? w - 32 : size
        icon.frame = NSRect(x: (w - iconW) / 2, y: h - size - 14, width: iconW, height: size)
        detail.addSubview(icon)
        loadThumbnail(for: hit, into: icon, size: CGSize(width: iconW, height: size))

        let top = icon.frame.minY - 28
        label(hit.app ? hit.url.deletingPathExtension().lastPathComponent : hit.column(1), top, 16, true)
        label((hit.column(2) as NSString).abbreviatingWithTildeInPath, top - 19, 12)
        let kind = (hit.folder || hit.url.pathExtension.isEmpty ? hit.column(3) : "File  ·  " + hit.column(3)) + (app == nil ? "" : "  ·  Running")
        let tag = NSButton(title: kind, target: self, action: #selector(filterKind))
        tag.bezelStyle = .roundRect
        tag.font = .systemFont(ofSize: 11.5)
        tag.toolTip = "Filter by type"
        tag.sizeToFit()
        let pill = min(w - 30, tag.frame.width + 12)
        tag.frame = NSRect(x: (w - pill) / 2, y: top - 46, width: pill, height: 22)
        detail.addSubview(tag)

        var commands: [(QuickCommand, String, String, String)] = [
            (.open, hit.app ? (app == nil ? "Launch Application" : "Switch to Application") :
                hit.folder ? "Open in Marke" : "Open", hit.app ? "macwindow" : "arrow.up.forward.square", "↩")
        ]
        if hit.folder && !hit.app {
            commands.append((.terminal, "Open in Terminal", "terminal", "⌘T"))
        }
        if !hit.folder { commands.append((.handlers, "Open With…", "square.stack", "⇧⌘O")) }
        if let app, app != NSRunningApplication.current {
            commands.append((.quit, "Quit Application", "xmark.circle", "⌥⌘Q"))
        }
        commands += [
            (.pin, pins.isPinned(hit.path) ? "Unpin Item" : "Pin Item", pins.isPinned(hit.path) ? "pin.slash" : "pin", "⌘P"),
            (.parent, "Show in Marke", "folder", "⌘D"),
            (.finder, "Show in Finder", "magnifyingglass", "⌥↩")
        ]
        if !hit.app {
            commands.append((.copyFile, "Copy File", "doc.on.clipboard", "⌥⌘C"))
            commands.append((.rename, "Rename…", "pencil", "⌘R"))
        }
        commands.append((.copy, "Copy Path", "doc.on.doc", "⇧⌘C"))

        showCommands(commands, top: top - 56)
    }

    private func showClipboardDetail(_ clip: ClipboardEntry, w: CGFloat, h: CGFloat) {
        let previewHeight = max(80, h - 240)
        if clip.kind == .image, let img = ClipboardStore.shared.image(for: clip) {
            let imageView = NSImageView(image: img)
            imageView.imageScaling = .scaleProportionallyUpOrDown
            imageView.frame = NSRect(x: 18, y: h - previewHeight - 14, width: w - 36, height: previewHeight)
            detail.addSubview(imageView)
        } else {
            let textScroll = NSScrollView(frame: NSRect(x: 16, y: h - previewHeight - 14, width: w - 32, height: previewHeight))
            textScroll.drawsBackground = false
            textScroll.hasVerticalScroller = true
            let tv = NSTextView(frame: NSRect(x: 0, y: 0, width: w - 32, height: previewHeight))
            tv.isEditable = false
            tv.drawsBackground = false
            tv.font = .monospacedSystemFont(ofSize: 12.5, weight: .regular)
            tv.textColor = .labelColor
            tv.string = clip.text
            textScroll.documentView = tv
            detail.addSubview(textScroll)
        }

        let metaY = h - previewHeight - 36
        let meta = NSTextField(labelWithString: clip.subtitle)
        meta.font = .systemFont(ofSize: 11.5)
        meta.textColor = .secondaryLabelColor
        meta.lineBreakMode = .byTruncatingMiddle
        meta.frame = NSRect(x: 18, y: metaY, width: w - 36, height: 18)
        detail.addSubview(meta)

        let commands: [(QuickCommand, String, String, String)] = [
            (.clipCopy, "Copy to Clipboard", "doc.on.doc", "↩"),
            (.clipPin, clip.pinned ? "Unpin Item" : "Pin Item", clip.pinned ? "pin.slash" : "pin", "⌘P"),
            (.clipEdit, "Edit Note / Text…", "pencil", "⌘E"),
            (.clipAdd, "Add New Clipboard Item…", "plus.circle", "⌘N"),
            (.clipSaveCurrent, "Save Current Clipboard", "tray.and.arrow.down", "⌘S"),
            (.clipDelete, "Delete Item", "trash", "⌘⌫")
        ]
        showCommands(commands, top: metaY - 8)
    }

    private func showCommands(_ commands: [(QuickCommand, String, String, String)], top: CGFloat) {
        let inset = Layout.gap
        let width = detail.bounds.width - inset * 2
        let line = NSBox(frame: NSRect(x: 16, y: top, width: detail.bounds.width - 32, height: 1))
        line.boxType = .separator
        detail.addSubview(line)
        let available = max(1, top - 2 * inset)
        let height = max(min(available, Layout.action), floor(available / Layout.action) * Layout.action)
        let viewport = NSScrollView(frame: NSRect(x: inset, y: top - inset - height, width: width, height: height))
        viewport.drawsBackground = false
        viewport.hasVerticalScroller = true
        viewport.scrollerStyle = .overlay
        actionRows.frame = NSRect(x: 0, y: 0, width: width, height: CGFloat(commands.count) * Layout.action)
        viewport.documentView = actionRows
        detail.addSubview(viewport)
        for (i, command) in commands.enumerated() {
            let (action, name, symbol, key) = command
            let button = QuickAction(title: "", target: self, action: #selector(detailAction(_:)))
            button.frame = NSRect(x: 0, y: CGFloat(i) * Layout.action, width: width, height: Layout.action - 2)
            button.tag = action.rawValue
            button.configure(name, symbol, key)
            actionRows.addSubview(button)
        }
        updateActionFocus()
    }

    private var actionButtons: [QuickAction] { actionRows.subviews.compactMap { $0 as? QuickAction } }
    private func updateActionFocus() {
        for (i, button) in actionButtons.enumerated() {
            button.selected = i == actionIndex
            if button.selected { button.scrollToVisible(button.bounds) }
        }
    }

    @objc private func filterKind() {
        guard hits.indices.contains(selection) else { return }
        let hit = hits[selection]
        filters.selectedSegment = hit.app ? 3 : hit.folder ? 2 : 1
        refresh()
    }

    @objc private func detailAction(_ sender: NSButton) {
        guard let command = QuickCommand(rawValue: sender.tag) else { return }
        if command == .handlers { openWith() } else { perform(command) }
    }

    private var runningApps: [NSRunningApplication] {
        NSWorkspace.shared.runningApplications.filter { $0.activationPolicy == .regular && !$0.isTerminated }
    }

    private func running(_ hit: QuickHit) -> NSRunningApplication? {
        runningApps.first { $0.bundleURL?.path == hit.path }
    }

    private func selectResult(_ index: Int) {
        selection = index
        if actionIndex != nil { toggleDetail() }
        else { highlight() }
    }

    @objc private func choose(_ sender: NSButton) {
        guard hits.indices.contains(sender.tag) else { return }
        selectResult(sender.tag)
        if let event = NSApp.currentEvent, event.type == .leftMouseUp || event.type == .leftMouseDown {
            if !clipboardActions && event.modifierFlags.contains(.option) { perform(.finder); return }
            if event.clickCount < 2 { return }
        }
        perform(clipboardActions ? .clipCopy : .open)
    }

    private func add(_ menu: NSMenu, _ name: String, _ command: QuickCommand, _ key: String = "",
                     _ flags: NSEvent.ModifierFlags = .command) {
        let item = menu.addItem(withTitle: name, action: #selector(menuAction(_:)), keyEquivalent: key)
        item.keyEquivalentModifierMask = flags
        item.tag = command.rawValue
        item.target = self
    }

    private func contextMenu(_ index: Int) -> NSMenu {
        let menu = NSMenu()
        let forClipboard = isClipboardMode || (hits.indices.contains(index) && hits[index].isClipboard)
        if forClipboard {
            if hits.indices.contains(index), let clip = hits[index].clipboard {
                selectResult(index)
                add(menu, "Copy to Clipboard", .clipCopy, "\r", [])
                add(menu, clip.pinned ? "Unpin Item" : "Pin Item", .clipPin, "p")
                add(menu, "Edit Note / Text…", .clipEdit, "e")
                add(menu, "Delete Item", .clipDelete, "\u{8}")
                menu.addItem(.separator())
            }
            add(menu, "Add New Clipboard Item…", .clipAdd, "n")
            add(menu, "Save Current Clipboard", .clipSaveCurrent, "s")
            if !ClipboardStore.shared.entries.isEmpty {
                menu.addItem(.separator())
                add(menu, "Clear Unpinned Clipboard", .clipClear)
            }
        } else if hits.indices.contains(index) {
            selectResult(index)
            let hit = hits[index]
            let app = running(hit)
            add(menu, hit.app ? (app == nil ? "Launch" : "Activate") : hit.folder ? "Open in Marke" : "Open", .open, "o")
            if !hit.folder {
                let item = menu.addItem(withTitle: "Open With    ⇧⌘O", action: nil, keyEquivalent: "")
                item.submenu = handlers(hit)
            }
            if let app, app != NSRunningApplication.current {
                add(menu, "Quit \(app.localizedName ?? hit.column(1))", .quit, "q", [.option,.command])
            }
            menu.addItem(.separator())
            if hit.folder && !hit.app {
                add(menu, "Open in Terminal", .terminal, "t")
            }
            add(menu, pins.isPinned(hit.path) ? "Unpin Item" : "Pin Item", .pin, "p")
            add(menu, "Show in Marke", .parent, "d")
            add(menu, "Show in Finder", .finder, "\r", .option)
            if !hit.app {
                add(menu, "Copy File", .copyFile, "c", [.option, .command])
                add(menu, "Rename…", .rename, "r")
            }
            add(menu, "Copy Path", .copy, "c", [.command,.shift])
        }
        menu.addItem(.separator())
        let filterMenu = NSMenu()
        add(filterMenu, "All", .filterAll, "1")
        add(filterMenu, "Files", .filterFiles, "2")
        add(filterMenu, "Folders", .filterFolders, "3")
        add(filterMenu, "Apps", .filterApps, "4")
        add(filterMenu, "Running Apps", .filterRunning, "5")
        if clipboardEnabled { add(filterMenu, "Clipboard History", .filterClipboard, "6") }
        let filterItem = menu.addItem(withTitle: "Mode / Filter", action: nil, keyEquivalent: "")
        filterItem.submenu = filterMenu

        if !query.isEmpty && !forClipboard { add(menu, "All Results in Marke", .all, "\r") }
        if !history.paths.isEmpty && !forClipboard { menu.addItem(.separator()); add(menu, "Clear Recent Items", .clear) }
        return menu
    }

    private func handlers(_ hit: QuickHit) -> NSMenu {
        let menu = NSMenu()
        let workspace = NSWorkspace.shared
        let preferred = workspace.urlForApplication(toOpen: hit.url)
        for url in workspace.urlsForApplications(toOpen: hit.url) {
            let name = url.deletingPathExtension().lastPathComponent + (url == preferred ? " (default)" : "")
            let item = menu.addItem(withTitle: name, action: #selector(useApp(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = url
            item.toolTip = url.path
            item.image = workspace.icon(forFile: url.path)
            item.image?.size = NSSize(width: 16, height: 16)
        }
        menu.addItem(.separator())
        add(menu, "Other…", .other)
        return menu
    }

    private func popup(_ menu: NSMenu) {
        inMenu = true
        menu.popUp(positioning: nil, at: NSPoint(x: 0, y: actions.bounds.height + 4), in: actions)
        inMenu = false
        if panel.isVisible && panel.firstResponder !== field.currentEditor() { panel.makeFirstResponder(field) }
    }

    @objc private func showActions() { popup(contextMenu(selection)) }
    private func openWith() {
        guard hits.indices.contains(selection), !clipboardActions, !hits[selection].folder else { NSSound.beep(); return }
        popup(handlers(hits[selection]))
    }
    @objc private func useApp(_ sender: NSMenuItem) {
        guard let url = sender.representedObject as? URL else { return }
        perform(.open, with: url)
    }
    @objc private func menuAction(_ sender: NSMenuItem) {
        if let command = QuickCommand(rawValue: sender.tag) { perform(command) }
    }

    private func promptClipboardEditor(existing: ClipboardEntry?) {
        inMenu = true
        let alert = NSAlert()
        alert.messageText = existing == nil ? "Add Clipboard Item" : "Edit Clipboard Item"
        alert.informativeText = "Save text, notes, and comma-separated tags locally."
        let container = NSView(frame: NSRect(x: 0, y: 0, width: 340, height: 150))
        let noteField = NSTextField(frame: NSRect(x: 0, y: 122, width: 340, height: 24))
        noteField.placeholderString = "Note / Title (optional)"
        noteField.stringValue = existing?.note ?? ""
        let tagsField = NSTextField(frame: NSRect(x: 0, y: 92, width: 340, height: 24))
        tagsField.placeholderString = "Tags (comma-separated, optional)"
        tagsField.stringValue = existing?.tags.joined(separator: ", ") ?? ""
        let textScroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 340, height: 84))
        textScroll.borderType = .bezelBorder
        textScroll.hasVerticalScroller = true
        let textView = NSTextView(frame: NSRect(x: 0, y: 0, width: 340, height: 84))
        textView.font = .systemFont(ofSize: 13)
        textView.string = existing?.text ?? ""
        textScroll.documentView = textView
        for v in [noteField, tagsField, textScroll] as [NSView] { container.addSubview(v) }
        alert.accessoryView = container
        alert.addButton(withTitle: "Save")
        alert.addButton(withTitle: "Cancel").keyEquivalent = "\u{1b}"
        let response = alert.runModal()
        inMenu = false
        if response == .alertFirstButtonReturn {
            let tags = tagsField.stringValue.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
            if let existing {
                ClipboardStore.shared.update(id: existing.id, text: textView.string, note: noteField.stringValue, tags: tags)
            } else {
                ClipboardStore.shared.addCustom(text: textView.string, note: noteField.stringValue, tags: tags, pinned: false)
            }
            update(immediate: true)
        }
        panel.makeKeyAndOrderFront(nil)
        panel.makeFirstResponder(field)
    }

    private func perform(_ command: QuickCommand, with handler: URL? = nil) {
        switch command {
        case .filterAll: filters.selectedSegment = 0; refresh(); return
        case .filterFiles: filters.selectedSegment = 1; refresh(); return
        case .filterFolders: filters.selectedSegment = 2; refresh(); return
        case .filterApps: filters.selectedSegment = 3; refresh(); return
        case .filterRunning: filters.selectedSegment = 4; refresh(); return
        case .filterClipboard: if clipboardEnabled { filters.selectedSegment = 5; refresh() }; return
        case .clear: history.clear(); update(immediate: true); return
        case .all: submit(.command); return
        case .clipAdd: promptClipboardEditor(existing: nil); return
        case .clipSaveCurrent:
            ClipboardStore.shared.captureCurrent(pin: true)
            update(immediate: true)
            return
        case .clipClear:
            ClipboardStore.shared.clearUnpinned()
            update(immediate: true)
            return
        case .clipCopy, .clipPaste:
            guard hits.indices.contains(selection), let clip = hits[selection].clipboard else { return }
            ClipboardStore.shared.copyToPasteboard(clip)
            dismissAnimated()
            return
        case .clipPin:
            guard hits.indices.contains(selection), let clip = hits[selection].clipboard else { return }
            ClipboardStore.shared.togglePin(id: clip.id)
            update(immediate: true)
            return
        case .clipEdit:
            guard hits.indices.contains(selection), let clip = hits[selection].clipboard else { return }
            promptClipboardEditor(existing: clip)
            return
        case .clipDelete:
            guard hits.indices.contains(selection), let clip = hits[selection].clipboard else { return }
            ClipboardStore.shared.delete(id: clip.id)
            update(immediate: true)
            return
        default: break
        }

        guard hits.indices.contains(selection) else { NSSound.beep(); return }
        let hit = hits[selection]
        guard !hit.isClipboard else { return }
        let workspace = NSWorkspace.shared
        if command == .quit {
            guard let app = running(hit), app != .current, app.terminate() else {
                NSSound.beep()
                return
            }
            return
        }
        guard (hit.app && running(hit) != nil) || quickAllowed(hit.path),
              FileManager.default.isReadableFile(atPath: hit.path) else {
            NSSound.beep()
            return
        }
        switch command {
        case .pin:
            pins.toggle(hit.path)
            update(immediate: true, onlyPins: pinnedOnly)
        case .terminal:
            dismissAnimated()
            let termURL = URL(fileURLWithPath: "/System/Applications/Utilities/Terminal.app")
            let config = NSWorkspace.OpenConfiguration()
            Task {
                _ = try? await workspace.open([hit.url], withApplicationAt: termURL, configuration: config)
            }
        case .copy:
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(hit.path, forType: .string)
            prompt.stringValue = "Path copied"
        case .copyFile:
            NSPasteboard.general.clearContents()
            NSPasteboard.general.writeObjects([hit.url as NSURL])
            prompt.stringValue = "File copied"
        case .rename:
            inMenu = true
            let alert = NSAlert()
            alert.messageText = "Rename Item"
            alert.informativeText = "Enter a new name for “\(hit.url.lastPathComponent)”:"
            let input = NSTextField(frame: NSRect(x: 0, y: 0, width: 320, height: 24))
            input.stringValue = hit.url.lastPathComponent
            alert.accessoryView = input
            alert.addButton(withTitle: "Rename")
            alert.addButton(withTitle: "Cancel").keyEquivalent = "\u{1b}"
            let resp = alert.runModal()
            inMenu = false
            if resp == .alertFirstButtonReturn {
                let newName = input.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
                if !newName.isEmpty && !newName.contains("/") && newName != hit.url.lastPathComponent {
                    let dest = hit.url.deletingLastPathComponent().appendingPathComponent(newName)
                    do {
                        try FileManager.default.moveItem(at: hit.url, to: dest)
                        update(immediate: true)
                    } catch {
                        NSAlert(error: error).runModal()
                    }
                }
            }
            panel.makeKeyAndOrderFront(nil)
            panel.makeFirstResponder(field)
        case .parent:
            guard let data = try? JSONEncoder().encode([hit.path]) else { return }
            dismissAnimated()
            deliver(String(decoding: data, as: UTF8.self), .reveal)
        case .finder:
            dismissAnimated()
            workspace.activateFileViewerSelecting([hit.url])
        case .other:
            dismissAnimated()
            let picker = NSOpenPanel()
            picker.allowedContentTypes = [.applicationBundle]
            picker.directoryURL = URL(fileURLWithPath: "/Applications")
            picker.prompt = "Open With"
            if picker.runModal() == .OK, let url = picker.url { perform(.open, with: url) }
        case .open:
            if hit.app { dismissImmediate() } else { dismissAnimated() }
            if hit.app, handler == nil, let app = running(hit), restoreRunningWindow(app) {
                history.record(hit.path)
            } else if hit.folder && !hit.app {
                deliver(hit.path, .marke)
                history.record(hit.path)
            } else {
                Task {
                    do {
                        let config = NSWorkspace.OpenConfiguration()
                        if let handler {
                            _ = try await workspace.open([hit.url], withApplicationAt: handler, configuration: config)
                        } else if hit.app {
                            if let id = Bundle(url: hit.url)?.bundleIdentifier {
                                config.createsNewApplicationInstance = running(hit) == nil && runningApps.contains {
                                    $0.bundleIdentifier == id && $0.bundleURL?.path != hit.path
                                }
                            }
                            _ = try await workspace.openApplication(at: hit.url, configuration: config)
                        } else {
                            _ = try await workspace.open(hit.url, configuration: config)
                        }
                        history.record(hit.path)
                    } catch {
                        NSAlert(error: error).runModal()
                    }
                }
            }
        default: break
        }
    }
}

@MainActor @_cdecl("marke_quick_search")
func quickSearch() { DispatchQueue.main.async { QuickSearch.shared.toggle() } }

@MainActor @_cdecl("marke_configure_quick")
func configureQuick(_ enabled: Bool, _ key: UnsafePointer<CChar>, _ scope: UInt8) {
    QuickSearch.shared.configure(enabled, String(cString: key), scope)
}

@MainActor @_cdecl("marke_configure_quick_extra")
func configureQuickExtra(_ clipboard: Bool, _ limit: UInt32, _ style: UInt8, _ tiles: Bool, _ compact: Bool, _ previews: Bool, _ winE: Bool) {
    QuickSearch.shared.configureExtra(clipboard: clipboard, limit: limit, style: style, tiles: tiles, compact: compact, previews: previews, winE: winE)
}

@MainActor @_cdecl("marke_registered")
func registered() -> Bool { QuickSearch.shared.registered }

@MainActor @_cdecl("marke_record")
func record(_ save: @escaping @convention(c) (UnsafePointer<CChar>) -> Void) {
    DispatchQueue.main.async { QuickSearch.shared.record(save) }
}

import ServiceManagement

private let loginItem = SMAppService.loginItem(identifier: "local.doomsday.Arke.Login")

@MainActor @_cdecl("marke_login_status")
func loginStatus() -> Int32 {
    if geteuid() == 0 { return -1 }
    switch loginItem.status {
    case .enabled: return 1
    case .requiresApproval: return 2
    case .notRegistered: return 0
    default: return -1
    }
}

@MainActor @_cdecl("marke_login_set")
func setLogin(_ enabled: Bool) {
    guard geteuid() != 0 else { return }
    defer { NotificationCenter.default.post(name: Notification.Name("MarkeLoginChanged"), object: nil) }
    do {
        if enabled {
            if loginItem.status != .requiresApproval { try loginItem.register() }
            if loginItem.status == .requiresApproval {
                SMAppService.openSystemSettingsLoginItems()
            }
        } else {
            try loginItem.unregister()
        }
    } catch {
        DispatchQueue.main.async {
            let alert = NSAlert()
            alert.messageText = "Couldn’t change Start Marke at login"
            alert.informativeText = error.localizedDescription
            alert.addButton(withTitle: "OK")
            alert.addButton(withTitle: "Open Login Items")
            if alert.runModal() == .alertSecondButtonReturn {
                SMAppService.openSystemSettingsLoginItems()
            }
        }
    }
}
