import AppKit
import AppIntents
import CoreSpotlight
import CryptoKit
import Security
import UniformTypeIdentifiers

struct SearchMarkeIntent: AppIntent {
    static let title: LocalizedStringResource = "Search Marke"
    static let description = IntentDescription("Find files and folders in Marke. Try “PDFs from last week” or “valor dist folder rusti”.")
    static let openAppWhenRun = true
    @Parameter(title: "Search") var query: String
    static var parameterSummary: some ParameterSummary {
        Summary("Search Marke for \(\.$query)")
    }

    @MainActor func perform() async throws -> some IntentResult {
        deliver(query, .search)
        return .result()
    }
}

typealias Receiver = @convention(c) (UnsafePointer<CChar>, UInt8) -> Void
@MainActor private var receiver: Receiver?
@MainActor private var pending: [(String, SearchAction)] = []

@MainActor func deliver(_ text: String, _ item: SearchAction) {
    guard !text.isEmpty, !text.utf8.contains(0) else { return }
    guard let receiver else { pending.append((text, item)); return }
    text.withCString { receiver($0, item.rawValue) }
    if item == .search || item == .marke || item == .reveal || item == .folder || item == .activate { NSApp.activate(ignoringOtherApps: true) }
}

private let domain = "local.doomsday.Arke.items"
private let preference = "MarkePublishToSpotlight"
private let index = CSSearchableIndex.default()
@MainActor private var published = [String: String]()
@MainActor private var waiting = [String]()
@MainActor private var synced = false
@MainActor private var busy = false
private let cleanup = "MarkeSpotlightCleanup"
@MainActor private var dirty = UserDefaults.standard.bool(forKey: cleanup) || enabled()
@MainActor private var retry = Date.distantPast
@MainActor private var failure: String?

private let teamSigned: Bool = {
    var code: SecStaticCode?
    var info: CFDictionary?
    guard SecStaticCodeCreateWithPath(Bundle.main.bundleURL as CFURL, [], &code) == errSecSuccess, let code,
          SecCodeCopySigningInformation(code, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess else { return false }
    return (info as? [String: Any])?[kSecCodeInfoTeamIdentifier as String] != nil
}()

@MainActor private func enabled() -> Bool {
    geteuid() != 0 && UserDefaults.standard.bool(forKey: preference)
}

@MainActor private func openResult(_ id: String) {
    guard enabled() else { return }
    if let path = published[id] { deliver(path, .marke) }
    else if !synced { waiting.append(id) }
}

@MainActor private final class ServiceMenu: NSObject, NSMenuDelegate {
    static let shared = ServiceMenu()
    private let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    private let menu = NSMenu()
    private var search: NSMenuItem!

    func install() {
        item.button?.image = NSImage(systemSymbolName: "folder.fill", accessibilityDescription: "Marke")
        item.button?.toolTip = "Marke"
        menu.delegate = self
        menu.autoenablesItems = false
        menu.addItem(withTitle: "Open Marke", action: #selector(openMarke), keyEquivalent: "").target = self
        search = menu.addItem(withTitle: "Quick Search", action: #selector(find), keyEquivalent: "")
        search.target = self
        menu.addItem(withTitle: "Window Switcher…", action: #selector(switcher), keyEquivalent: "").target = self
        menu.addItem(.separator())
        menu.addItem(withTitle: "Quit Marke", action: #selector(quit), keyEquivalent: "q").target = self
        item.menu = menu
        NotificationCenter.default.addObserver(self, selector: #selector(refresh),
            name: Notification.Name("MarkeLoginChanged"), object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(refresh),
            name: NSApplication.didBecomeActiveNotification, object: nil)
        refresh()
    }

    var sessionOverride: Bool? { didSet { refresh() } }
    @objc private func refresh() { item.isVisible = sessionOverride ?? (loginStatus() == 1) }
    func menuNeedsUpdate(_ menu: NSMenu) { search.isEnabled = QuickSearch.shared.enabled }
    @objc private func openMarke() { deliver("home", .activate) }
    @objc private func find() { quickSearch() }
    @objc private func switcher() { switcherOptions() }
    @objc private func quit() { deliver("quit", .quit) }
}

@MainActor @_cdecl("marke_service_shortcuts")
func serviceShortcuts() -> UInt8 {
    var flags: UInt8 = 0
    if QuickSearch.shared.registered { flags |= 1 }
    if WindowSwitcher.shared.receivingEvents { flags |= 2 }
    if QuickSearch.shared.launcherRegistered { flags |= 4 }
    return flags
}

@MainActor @_cdecl("marke_service_mode")
func serviceMode(_ mode: Int32) {
    guard geteuid() != 0 else { return }
    ServiceMenu.shared.sessionOverride = mode == 0 ? nil : mode > 0
    WindowSwitcher.shared.suspended = mode < 0
}

@MainActor @_cdecl("marke_start")
func start(_ callback: @escaping Receiver) {
    FileViewer.shared.install()
    receiver = callback
    QuickSearch.shared.install()
    if geteuid() != 0 { ServiceMenu.shared.install() }
    for (text, item) in pending { deliver(text, item) }
    pending.removeAll()
    guard let delegate = NSApp.delegate else { return }
    let selector = NSSelectorFromString("application:continueUserActivity:restorationHandler:")
    let handler: @convention(block) (AnyObject, NSApplication, NSUserActivity, AnyObject) -> Bool = {
        _, _, activity, _ in
        guard activity.activityType == CSSearchableItemActionType,
              let id = activity.userInfo?[CSSearchableItemActivityIdentifier] as? String,
              id.hasPrefix(domain + ".") else { return false }
        openResult(id)
        return true
    }
    if !class_addMethod(type(of: delegate), selector, imp_implementationWithBlock(handler), "B@:@@@") {
        NSLog("Marke could not register the Spotlight activation handler")
    }
}

@MainActor @_cdecl("marke_options")
func options() {
    let alert = NSAlert()
    alert.messageText = "Spotlight"
    alert.informativeText = """
    Press ⌘Space and select Open in Marke to choose a match, or Search Marke to see all results in Marke. Try “videos downloaded yesterday”.

    \(enabled() ? "Sharing is on." : "Sharing is off.") Optionally show up to 1,000 files and 1,000 folders from Marke’s local index in Spotlight. Names and up to four ancestor folder names appear in system search. Opening a result reveals it in Marke. Turning this off removes Marke’s entries.
    """
    if !teamSigned {
        alert.informativeText = "This build has no Apple Team ID. macOS may block Marke results and actions in Spotlight. Use ⌘K inside Marke to search."
        if !enabled() { alert.addButton(withTitle: "OK"); alert.runModal(); return }
    }
    if let failure { alert.informativeText += "\n\nSpotlight update failed. " + failure }
    if geteuid() != 0 { alert.addButton(withTitle: enabled() ? "Stop Sharing" : "Share Names") }
    alert.addButton(withTitle: "Cancel").keyEquivalent = "\u{1b}"
    if alert.runModal() == .alertFirstButtonReturn && geteuid() != 0 {
        UserDefaults.standard.set(!enabled(), forKey: preference)
        dirty = true
        retry = .distantPast
        if !enabled() {
            published.removeAll()
            waiting.removeAll()
            sync(nil)
        }
    }
}

@MainActor @_cdecl("marke_state")
func state() -> Int32 {
    if busy || Date() < retry { return 0 }
    if enabled() { return dirty ? 2 : 3 }
    return dirty ? 1 : 0
}

@MainActor @_cdecl("marke_sync")
func sync(_ json: UnsafePointer<CChar>?) {
    guard !busy else { return }
    let share = enabled()
    var paths = [String: Bool]()
    if share {
        guard let json, let decoded = try? JSONDecoder().decode([String: Bool].self, from: Data(bytes: json, count: strlen(json))) else { return }
        paths = decoded
    }
    if share { UserDefaults.standard.set(true, forKey: cleanup) }
    busy = true
    dirty = false
    Task { @MainActor in
        defer { busy = false }
        do {
            var next = [String: String]()
            var additions = [CSSearchableItem]()
            for (path, folder) in paths {
                let id = identifier(path, folder)
                next[id] = path
                if synced && published[id] != nil { continue }
                let url = URL(fileURLWithPath: path, isDirectory: folder)
                let attrs = CSSearchableItemAttributeSet(contentType: folder ? .folder : .data)
                attrs.title = url.lastPathComponent
                attrs.displayName = attrs.title
                attrs.contentDescription = "Marke · " + url.deletingLastPathComponent().lastPathComponent
                attrs.keywords = ["Marke", folder ? "folder" : "file", url.pathExtension] + Array(url.deletingLastPathComponent().pathComponents.suffix(4))
                let item = CSSearchableItem(uniqueIdentifier: id, domainIdentifier: domain, attributeSet: attrs)
                item.expirationDate = Date().addingTimeInterval(30 * 86400)
                additions.append(item)
            }
            if !synced || !share {
                try await index.deleteSearchableItems(withDomainIdentifiers: [domain])
            } else {
                let removed = published.keys.filter { next[$0] == nil }
                if !removed.isEmpty { try await index.deleteSearchableItems(withIdentifiers: removed) }
            }
            for offset in stride(from: 0, to: additions.count, by: 200) {
                if !enabled() { break }
                try await index.indexSearchableItems(Array(additions[offset...].prefix(200)))
            }
            failure = nil
            if !share { UserDefaults.standard.removeObject(forKey: cleanup) }
            synced = true
            published = enabled() ? next : [:]
            for id in waiting { openResult(id) }
            waiting.removeAll()
        } catch {
            failure = error.localizedDescription
            retry = Date().addingTimeInterval(300)
            synced = false
            dirty = true
            NSLog("Marke Spotlight update failed: %@", error.localizedDescription)
        }
    }
}

struct MarkeItem: AppEntity {
    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Marke Item"
    static let defaultQuery = MarkeQuery()
    let id: String
    let path: String
    let folder: Bool
    var displayRepresentation: DisplayRepresentation {
        let url = URL(fileURLWithPath: path, isDirectory: folder)
        return DisplayRepresentation(title: "\(url.lastPathComponent)",
            subtitle: "\(url.deletingLastPathComponent().path)",
            image: .init(systemName: folder ? "folder" : "doc"))
    }
}

private struct Hit: Decodable { let path: String; let folder: Bool }

actor Results {
    static let shared = Results()
    private var items = [String: MarkeItem]()
    func resolve(_ ids: [String]) -> [MarkeItem] { ids.compactMap { items[$0] } }
    func search(_ query: String, scope: UInt8 = 7) throws -> [MarkeItem] {
        guard !query.isEmpty, !query.utf8.contains(0), geteuid() != 0,
              let json = query.withCString({ marke_matches($0, scope) }) else { return [] }
        defer { marke_release(json) }
        let rows = try JSONDecoder().decode([Hit].self, from: Data(bytes: json, count: strlen(json)))
        if items.count > 512 { items.removeAll() }
        return rows.map { row in
            let id = identifier(row.path, row.folder)
            let item = MarkeItem(id: id, path: row.path, folder: row.folder)
            items[id] = item
            return item
        }
    }
}

private func identifier(_ path: String, _ folder: Bool) -> String {
    let hash = SHA256.hash(data: Data(([folder ? 1 : 0] as [UInt8]) + path.utf8))
    return domain + "." + Data(hash).base64EncodedString()
}

struct MarkeQuery: EntityStringQuery {
    func entities(for identifiers: [String]) async throws -> [MarkeItem] {
        await Results.shared.resolve(identifiers)
    }
    func entities(matching string: String) async throws -> [MarkeItem] {
        try await Results.shared.search(string)
    }
    func suggestedEntities() async throws -> [MarkeItem] { [] }
}

struct OpenMarkeItem: AppIntent {
    static let title: LocalizedStringResource = "Open in Marke"
    static let openAppWhenRun = true
    @Parameter(title: "File or folder") var item: MarkeItem
    static var parameterSummary: some ParameterSummary {
        Summary("Open \(\.$item) in Marke")
    }
    @MainActor func perform() async throws -> some IntentResult {
        deliver(item.path, .marke)
        return .result()
    }
}

@MainActor private final class FileViewer: NSObject {
    static let shared = FileViewer()
    static let key = "NSFileViewer"
    static let previous = "MarkePreviousFileViewer"
    static let identifier = "local.doomsday.Arke"

    func install() {
        guard geteuid() != 0 else { return }
        NSAppleEventManager.shared().setEventHandler(self, andSelector: #selector(reveal(_:reply:)),
            forEventClass: AEEventClass(kCoreEventClass), andEventID: AEEventID(kAEOpenDocuments))
        NSAppleEventManager.shared().setEventHandler(self, andSelector: #selector(reveal(_:reply:)),
            forEventClass: AEEventClass(kAEMiscStandards), andEventID: AEEventID(kAEMakeObjectsVisible))
    }

    @objc func reveal(_ event: NSAppleEventDescriptor, reply: NSAppleEventDescriptor) {
        guard let direct = event.paramDescriptor(forKeyword: keyDirectObject) else { return }
        var groups = [String: [String]]()
        func collect(_ value: NSAppleEventDescriptor) {
            if value.descriptorType == typeAEList {
                for i in 0..<value.numberOfItems {
                    if let child = value.atIndex(i + 1) { collect(child) }
                }
                return
            }
            var resolved = value.fileURLValue ?? value.coerce(toDescriptorType: typeFileURL)?.fileURLValue
            if resolved == nil && value.descriptorType == typeBookmarkData {
                var stale = false
                resolved = try? URL(resolvingBookmarkData: value.data, options: [.withoutUI, .withoutMounting],
                                    relativeTo: nil, bookmarkDataIsStale: &stale)
            }
            guard let url = resolved,
                  url.isFileURL, url.host == nil || url.host == "" || url.host == "localhost" else { return }
            let path = url.standardizedFileURL
            if event.eventID == AEEventID(kAEOpenDocuments),
               (try? path.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true {
                deliver(path.path, .folder)
                return
            }
            groups[path.deletingLastPathComponent().path, default: []].append(path.path)
        }
        collect(direct)
        for paths in groups.values {
            if let data = try? JSONEncoder().encode(paths), let json = String(data: data, encoding: .utf8) {
                deliver(json, .reveal)
            }
        }
    }
}

@MainActor @_cdecl("marke_install_viewer")
func installViewer() {
    FileViewer.shared.install()
    NotificationCenter.default.addObserver(forName: NSApplication.willFinishLaunchingNotification,
        object: nil, queue: .main) { _ in
        MainActor.assumeIsolated { FileViewer.shared.install() }
    }
}

@MainActor @_cdecl("marke_is_viewer")
func isViewer() -> Bool {
    UserDefaults.standard.persistentDomain(forName: UserDefaults.globalDomain)?[FileViewer.key] as? String == FileViewer.identifier
}

@MainActor @_cdecl("marke_set_viewer")
func setViewer(_ active: Bool) {
    guard geteuid() != 0, active != isViewer() else { return }
    let prefs = UserDefaults.standard
    if active {
        let current = prefs.persistentDomain(forName: UserDefaults.globalDomain)?[FileViewer.key] as? String
        prefs.set(current, forKey: FileViewer.previous)
    }
    let value = active ? FileViewer.identifier : prefs.string(forKey: FileViewer.previous)
    CFPreferencesSetValue(FileViewer.key as CFString, value as CFString?, kCFPreferencesAnyApplication,
                          kCFPreferencesCurrentUser, kCFPreferencesAnyHost)
    if !CFPreferencesSynchronize(kCFPreferencesAnyApplication, kCFPreferencesCurrentUser, kCFPreferencesAnyHost) {
        DispatchQueue.main.async {
            let alert = NSAlert()
            alert.messageText = "Couldn’t update the macOS file viewer."
            alert.runModal()
        }
    }
}

func quickAllowed(_ path: String) -> Bool {
    path.withCString { marke_quick_allowed($0) }
}
