import AppKit
import ApplicationServices
import ScreenCaptureKit

enum SwitchScope: Int {
    case off, active, all

    func includes(tier: WindowTier) -> Bool {
        switch self {
        case .off: return false
        case .active: return tier == .foreground
        case .all: return true
        }
    }

    // Current-Space windows (including covered and Stage Manager strip windows)
    // belong to the foreground tier; minimized, hidden, and other-Space windows
    // belong to the background tier.
    func includes(minimized: Bool, hidden: Bool, onCurrentSpace: Bool = true) -> Bool {
        let tier: WindowTier = (!minimized && !hidden && onCurrentSpace) ? .foreground : .background
        return includes(tier: tier)
    }
}

enum WindowTier: Int, Comparable {
    case foreground = 0
    case background = 1

    static func < (lhs: Self, rhs: Self) -> Bool { lhs.rawValue < rhs.rawValue }
}

struct SwitchSelection {
    var index = 0
    var query = ""

    mutating func move(_ step: Int, count: Int) {
        guard count > 0 else { index = 0; return }
        index = ((index + step) % count + count) % count
    }

    func matches(_ name: String) -> Bool {
        query.isEmpty || name.localizedCaseInsensitiveContains(query)
    }
}

private func attribute(_ element: AXUIElement, _ key: String) -> CFTypeRef? {
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(element, key as CFString, &value) == .success else { return nil }
    return value
}

private func axFrame(of element: AXUIElement) -> CGRect? {
    guard let position = attribute(element, kAXPositionAttribute),
          let size = attribute(element, kAXSizeAttribute),
          CFGetTypeID(position) == AXValueGetTypeID(),
          CFGetTypeID(size) == AXValueGetTypeID() else { return nil }
    var frame = CGRect.zero
    guard AXValueGetValue(position as! AXValue, .cgPoint, &frame.origin),
          AXValueGetValue(size as! AXValue, .cgSize, &frame.size) else { return nil }
    return frame
}

private func isFullScreenAXWindow(_ element: AXUIElement) -> Bool {
    attribute(element, "AXFullScreen") as? Bool == true
}

// AX has no public window-number attribute. Match each window record only once,
// in front-to-back order, even when several windows have identical bounds.
struct ScreenWindow {
    let id: CGWindowID
    let frame: CGRect
    let rank: Int
    let title: String?

    static func inventory(onScreenOnly: Bool = true) -> [pid_t: [ScreenWindow]] {
        let options: CGWindowListOption = onScreenOnly
            ? [.optionOnScreenOnly, .excludeDesktopElements]
            : [.excludeDesktopElements]
        let list = CGWindowListCopyWindowInfo(options, 0) as? [[String: Any]] ?? []
        var result = [pid_t: [ScreenWindow]]()
        for (rank, info) in list.enumerated() {
            guard info[kCGWindowLayer as String] as? Int == 0,
                  let id = info[kCGWindowNumber as String] as? CGWindowID,
                  let pid = info[kCGWindowOwnerPID as String] as? pid_t,
                  let bounds = info[kCGWindowBounds as String] as? NSDictionary,
                  let frame = CGRect(dictionaryRepresentation: bounds),
                  frame.width > 4, frame.height > 4,
                  !(frame.minY <= 2 && frame.height <= 36 && frame.width >= 800) else { continue }
            result[pid, default: []].append(.init(id: id, frame: frame, rank: rank,
                title: info[kCGWindowName as String] as? String))
        }
        return result
    }

    private static func matchesFrame(_ a: CGRect, _ b: CGRect) -> Bool {
        abs(a.minX - b.minX) <= 2 && abs(a.minY - b.minY) <= 2
            && abs(a.width - b.width) <= 2 && abs(a.height - b.height) <= 2
    }

    static func take(_ windows: inout [Self], frame: CGRect, title: String) -> Self? {
        if let exact = takeExactOrTitled(&windows, frame: frame, title: title) {
            return exact
        }
        return takeByAspect(&windows, frame: frame)
    }

    static func takeExactOrTitled(_ windows: inout [Self], frame: CGRect, title: String) -> Self? {
        let candidates = windows.indices.filter { matchesFrame(windows[$0].frame, frame) }
        if let i = candidates.first(where: { windows[$0].title == title }) {
            return windows.remove(at: i)
        }
        if !title.isEmpty {
            let named = windows.indices.filter { windows[$0].title == title }
            if named.count == 1 { return windows.remove(at: named[0]) }
        }
        guard let i = candidates.first(where: { title.isEmpty || (windows[$0].title ?? "").isEmpty }) else {
            return nil
        }
        return windows.remove(at: i)
    }

    // Stage Manager scales strip thumbnails and omits titles when Screen Recording
    // is off; match remaining on-screen records by closest aspect ratio.
    static func takeByAspect(_ windows: inout [Self], frame: CGRect?) -> Self? {
        guard !windows.isEmpty else { return nil }
        guard let frame, frame.height > 0 else { return windows.removeFirst() }
        let targetAspect = frame.width / frame.height
        let best = windows.indices.min { a, b in
            let ra = windows[a].frame.height > 0 ? windows[a].frame.width / windows[a].frame.height : targetAspect
            let rb = windows[b].frame.height > 0 ? windows[b].frame.width / windows[b].frame.height : targetAspect
            return abs(ra - targetAspect) < abs(rb - targetAspect)
        }
        guard let i = best else { return nil }
        return windows.remove(at: i)
    }
}

private struct SwitchTarget: @unchecked Sendable {
    let pid: pid_t
    let name: String
    let title: String
    let frame: CGRect?
    let screen: ScreenWindow?
    let tier: WindowTier
    let status: String
    let element: AXUIElement?
    let localNumber: Int?

    static func collect(pid: pid_t, name: String, hidden: Bool,
                        onScreenRecords: [ScreenWindow], allRecords: [ScreenWindow] = [],
                        scope: SwitchScope, inFullScreenSpace: Bool = false,
                        screenSizes: [CGSize] = []) -> [Self] {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.15)
        let windows = attribute(app, kAXWindowsAttribute) as? [AXUIElement] ?? []

        struct Candidate {
            let element: AXUIElement
            let role: String?
            let minimized: Bool
            let fullScreen: Bool
            let title: String
            let frame: CGRect?
            var onScreen: ScreenWindow?
            var preview: ScreenWindow?
        }

        var candidates = [Candidate]()
        for window in windows {
            AXUIElementSetMessagingTimeout(window, 0.15)
            let role = attribute(window, kAXSubroleAttribute) as? String
            guard role == kAXStandardWindowSubrole || role == kAXDialogSubrole else { continue }
            let minimized = attribute(window, kAXMinimizedAttribute) as? Bool ?? false
            let title = attribute(window, kAXTitleAttribute) as? String ?? ""
            let frame = axFrame(of: window)
            let matchesScreen = frame.map { f in
                f.height >= 400 && screenSizes.contains {
                    abs(f.width - $0.width) <= 2 && abs(f.height - $0.height) <= 2
                }
            } ?? false
            let fullScreen = isFullScreenAXWindow(window) || matchesScreen
            candidates.append(Candidate(element: window, role: role, minimized: minimized,
                                        fullScreen: fullScreen, title: title, frame: frame,
                                        onScreen: nil, preview: nil))
        }

        var onScreenRemaining = onScreenRecords
        // Pass 1: exact bounds or title matches against current-Space on-screen records.
        if !hidden {
            for i in candidates.indices where !candidates[i].minimized {
                if let frame = candidates[i].frame,
                   let hit = ScreenWindow.takeExactOrTitled(&onScreenRemaining, frame: frame,
                                                            title: candidates[i].title) {
                    candidates[i].onScreen = hit
                }
            }
            // Pass 2: remaining current-Space records (e.g. Stage Manager thumbnails).
            for i in candidates.indices where !candidates[i].minimized && candidates[i].onScreen == nil {
                if let hit = ScreenWindow.takeByAspect(&onScreenRemaining, frame: candidates[i].frame) {
                    candidates[i].onScreen = hit
                }
            }
        }

        let claimedIDs = Set(candidates.compactMap { $0.onScreen?.id })
        var allRemaining = allRecords.filter { !claimedIDs.contains($0.id) }

        var result = [Self]()
        for i in candidates.indices {
            var item = candidates[i]
            let onCurrentSpace = item.onScreen != nil
            let isActiveWindow = !item.minimized && !hidden
                && (onCurrentSpace || item.fullScreen || inFullScreenSpace)
            let tier: WindowTier = isActiveWindow ? .foreground : .background
            guard scope.includes(tier: tier) else { continue }
            if item.onScreen == nil && !item.minimized && !hidden, let frame = item.frame {
                item.preview = ScreenWindow.take(&allRemaining, frame: frame, title: item.title)
            }
            let status: String
            if item.minimized {
                status = "Minimized"
            } else if hidden {
                status = "Hidden"
            } else if item.fullScreen {
                status = "Full Screen"
            } else if tier == .foreground {
                status = ""
            } else {
                status = "Other Space"
            }
            let screen = item.onScreen ?? item.preview
            let rank = onCurrentSpace ? item.onScreen?.rank : nil
            let rankedScreen = screen.map { ScreenWindow(id: $0.id, frame: $0.frame, rank: rank ?? Int.max, title: $0.title) }
            result.append(Self(pid: pid, name: name, title: item.title,
                               frame: item.frame ?? rankedScreen?.frame,
                               screen: rankedScreen, tier: tier, status: status,
                               element: item.element, localNumber: nil))
        }

        // Some apps (e.g. Chromium/Brave) omit off-Space Full Screen windows from kAXWindowsAttribute.
        // Recover them from the compositor window list when their frame matches a display size.
        if !hidden && !screenSizes.isEmpty {
            let claimedPreviewIDs = Set(result.compactMap { $0.screen?.id })
            for record in allRemaining where !claimedPreviewIDs.contains(record.id) {
                let isDisplayFullScreen = record.frame.height >= 400 && screenSizes.contains {
                    abs(record.frame.width - $0.width) <= 2 && abs(record.frame.height - $0.height) <= 2
                }
                guard isDisplayFullScreen else { continue }
                let ranked = ScreenWindow(id: record.id, frame: record.frame, rank: Int.max, title: record.title)
                result.append(Self(pid: pid, name: name, title: record.title ?? "",
                                   frame: record.frame, screen: ranked, tier: .foreground,
                                   status: "Full Screen", element: nil, localNumber: nil))
            }
        }
        return result
    }

    // Recover non-placeholder off-Space Desktop windows when macOS AX omits windows
    // belonging to another Space (for instance when Option-Tab is pressed in Full Screen).
    static func recoverOffSpaceWindows(pid: pid_t, name: String, records: [ScreenWindow],
                                       claimedIDs: Set<CGWindowID>,
                                       screenSizes: [CGSize]) -> [Self] {
        var result = [Self]()
        for record in records where !claimedIDs.contains(record.id) {
            let frame = record.frame
            let title = record.title ?? ""
            guard frame.width >= 200, frame.height >= 160 else { continue }
            if frame.height <= 40 && frame.width >= 800 && title.isEmpty { continue }
            if frame.width == 500 && frame.height == 500 && frame.minX <= 1 && title.isEmpty { continue }
            let isDisplayFS = frame.height >= 400 && screenSizes.contains {
                abs(frame.width - $0.width) <= 2 && abs(frame.height - $0.height) <= 2
            }
            guard !title.isEmpty || isDisplayFS || (frame.width >= 600 && frame.height >= 400) else {
                continue
            }
            let ranked = ScreenWindow(id: record.id, frame: frame, rank: Int.max, title: record.title)
            result.append(Self(pid: pid, name: name, title: title,
                               frame: frame, screen: ranked, tier: .foreground,
                               status: isDisplayFS ? "Full Screen" : "",
                               element: nil, localNumber: nil))
        }
        return result
    }

    @MainActor private static var desktopCache = [pid_t: [Self]]()

    @MainActor static func warmDesktopCache() async {
        guard !frontIsFullScreen(NSWorkspace.shared.frontmostApplication?.processIdentifier) else { return }
        _ = await list(.active)
    }

    @MainActor static func frontIsFullScreen(_ frontPid: pid_t?) -> Bool {
        guard let frontPid else { return false }
        if frontPid == getpid() {
            return NSApp.windows.contains {
                ($0.isKeyWindow || $0.isMainWindow) && $0.styleMask.contains(.fullScreen)
            }
        }
        let app = AXUIElementCreateApplication(frontPid)
        AXUIElementSetMessagingTimeout(app, 0.15)
        for attr in [kAXFocusedWindowAttribute, kAXMainWindowAttribute] {
            if let ref = attribute(app, attr), CFGetTypeID(ref) == AXUIElementGetTypeID() {
                if isFullScreenAXWindow(ref as! AXUIElement) { return true }
            }
        }
        return false
    }

    @MainActor static func list(_ scope: SwitchScope) async -> [Self] {
        let onScreen = ScreenWindow.inventory(onScreenOnly: true)
        let front = NSWorkspace.shared.frontmostApplication?.processIdentifier
        let inFullScreenSpace = frontIsFullScreen(front)
        let allRecords = ScreenWindow.inventory(onScreenOnly: false)
        let effectiveScope = scope
        var result = [Self]()

        for window in NSApp.windows where !(window is NSPanel) && window.level == .normal {
            let number = window.windowNumber
            let screen = onScreen[getpid()]?.first { Int($0.id) == number }
            let onSpace = screen != nil || (window.isVisible && window.isOnActiveSpace)
            let isFullScreenWin = window.styleMask.contains(.fullScreen)
            let isActiveWin = !window.isMiniaturized && !NSApp.isHidden
                && (onSpace || isFullScreenWin || inFullScreenSpace)
            let tier: WindowTier = isActiveWin ? .foreground : .background
            guard effectiveScope.includes(tier: tier) else { continue }
            guard number > 0, window.isVisible || window.isMiniaturized || NSApp.isHidden else { continue }
            let status = window.isMiniaturized ? "Minimized"
                : NSApp.isHidden ? "Hidden"
                : isFullScreenWin ? "Full Screen"
                : tier == .foreground ? "" : "Other Space"
            let preview = screen ?? allRecords[getpid()]?.first { Int($0.id) == number }
            result.append(Self(pid: getpid(), name: "Marke", title: window.title,
                               frame: window.frame, screen: preview, tier: tier, status: status,
                               element: nil, localNumber: number))
        }

        let screenSizes = NSScreen.screens.map(\.frame.size)
        var byPid = [pid_t: [Self]]()
        await withTaskGroup(of: (pid_t, String, Bool, [Self]).self) { group in
            for app in NSWorkspace.shared.runningApplications where app.activationPolicy == .regular {
                let pid = app.processIdentifier, hidden = app.isHidden
                guard pid > 0, pid != getpid() else { continue }
                guard !hidden || effectiveScope == .all else { continue }
                let spaceFrames = onScreen[pid] ?? []
                let widerFrames = allRecords[pid] ?? []
                let name = app.localizedName ?? "Application"
                group.addTask {
                    let items = Self.collect(pid: pid, name: name, hidden: hidden,
                                             onScreenRecords: spaceFrames, allRecords: widerFrames,
                                             scope: effectiveScope, inFullScreenSpace: inFullScreenSpace,
                                             screenSizes: screenSizes)
                    return (pid, name, hidden, items)
                }
            }
            for await (pid, name, hidden, items) in group {
                var finalItems = items
                if inFullScreenSpace && !hidden && !items.contains(where: { $0.status != "Full Screen" }) {
                    let widerFrames = allRecords[pid] ?? []
                    let claimed = Set(items.compactMap { $0.screen?.id })
                    if let cached = desktopCache[pid] {
                        for item in cached {
                            if let id = item.screen?.id {
                                guard !claimed.contains(id),
                                      let live = widerFrames.first(where: { $0.id == id }) else { continue }
                                let ranked = ScreenWindow(id: live.id, frame: live.frame, rank: Int.max, title: live.title)
                                finalItems.append(Self(pid: item.pid, name: item.name,
                                                       title: item.title.isEmpty ? (live.title ?? "") : item.title,
                                                       frame: live.frame, screen: ranked, tier: .foreground,
                                                       status: item.status, element: item.element,
                                                       localNumber: nil))
                            } else if !widerFrames.isEmpty {
                                finalItems.append(item)
                            }
                        }
                    } else {
                        finalItems += Self.recoverOffSpaceWindows(pid: pid, name: name, records: widerFrames,
                                                                  claimedIDs: claimed, screenSizes: screenSizes)
                    }
                }
                byPid[pid] = finalItems
                result += finalItems
            }
        }

        if !inFullScreenSpace {
            var updated = [pid_t: [Self]]()
            for (pid, items) in byPid {
                updated[pid] = items.filter { $0.tier == .foreground && $0.status != "Full Screen" }
            }
            desktopCache = updated
        }

        // Foreground windows first (front-to-back), then background windows.
        result.sort {
            let r0 = $0.tier == .foreground ? ($0.screen?.rank ?? Int.max) : Int.max
            let r1 = $1.tier == .foreground ? ($1.screen?.rank ?? Int.max) : Int.max
            return ($0.tier, r0, $0.name, $0.title) < ($1.tier, r1, $1.name, $1.title)
        }
        if front == getpid(), let keyNumber = NSApp.keyWindow?.windowNumber,
           let index = result.firstIndex(where: { $0.localNumber == keyNumber }), index > 0 {
            let current = result.remove(at: index)
            result.insert(current, at: 0)
        } else if let index = result.firstIndex(where: { $0.pid == front && $0.tier == .foreground }), index > 0 {
            let current = result.remove(at: index)
            result.insert(current, at: 0)
        }
        return result
    }

    @MainActor func focus() {
        if let localNumber, let window = NSApp.window(withWindowNumber: localNumber) {
            NSApp.unhide(nil)
            window.deminiaturize(nil)
            let activateSelf: @MainActor () -> Void = {
                NSApp.activate(ignoringOtherApps: true)
                window.makeKeyAndOrderFront(nil)
            }
            if !window.isOnActiveSpace {
                let config = NSWorkspace.OpenConfiguration()
                config.activates = true
                NSWorkspace.shared.openApplication(at: Bundle.main.bundleURL, configuration: config) { _, _ in
                    Task { @MainActor in activateSelf() }
                }
            } else {
                activateSelf()
            }
            return
        }
        guard let app = NSRunningApplication(processIdentifier: pid) else { return }
        if app.isHidden { app.unhide() }
        let axApp = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(axApp, 0.5)

        let resolveElement: () -> AXUIElement? = {
            if let element {
                AXUIElementSetMessagingTimeout(element, 0.5)
                if attribute(element, kAXRoleAttribute) != nil { return element }
            }
            guard let windows = attribute(axApp, kAXWindowsAttribute) as? [AXUIElement] else { return nil }
            var firstStandard: AXUIElement?
            for w in windows {
                AXUIElementSetMessagingTimeout(w, 0.15)
                let role = attribute(w, kAXSubroleAttribute) as? String
                guard role == kAXStandardWindowSubrole || role == kAXDialogSubrole else { continue }
                if firstStandard == nil { firstStandard = w }
                let wTitle = attribute(w, kAXTitleAttribute) as? String ?? ""
                if status == "Full Screen" && isFullScreenAXWindow(w) { return w }
                if !title.isEmpty && wTitle == title { return w }
            }
            return firstStandard
        }

        let validElement = resolveElement()
        let raiseWindow: @MainActor () -> Void = {
            guard let targetEl = validElement ?? resolveElement() else { return }
            if attribute(targetEl, kAXMinimizedAttribute) as? Bool == true {
                AXUIElementSetAttributeValue(targetEl, kAXMinimizedAttribute as CFString, kCFBooleanFalse)
            }
            AXUIElementSetAttributeValue(targetEl, kAXMainAttribute as CFString, kCFBooleanTrue)
            AXUIElementSetAttributeValue(axApp, kAXFocusedWindowAttribute as CFString, targetEl)
            AXUIElementPerformAction(targetEl, kAXRaiseAction as CFString)
        }

        if #available(macOS 14.0, *), NSApp.isActive {
            NSApp.yieldActivation(to: app)
        }
        let targetPid = pid
        let bundleURL = app.bundleURL
        let needsSpaceSwitch = validElement == nil || status == "Full Screen" || screen?.rank == Int.max
        let openViaWorkspace: @MainActor () -> Void = {
            guard let bundleURL else {
                _ = app.activate(options: [])
                AXUIElementSetAttributeValue(axApp, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
                raiseWindow()
                return
            }
            let config = NSWorkspace.OpenConfiguration()
            config.activates = true
            NSWorkspace.shared.openApplication(at: bundleURL, configuration: config) { _, _ in
                Task { @MainActor in
                    _ = app.activate(options: [])
                    AXUIElementSetAttributeValue(axApp, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
                    raiseWindow()
                }
            }
        }
        if needsSpaceSwitch {
            openViaWorkspace()
        } else {
            raiseWindow()
            let activated = app.activate(options: [])
            AXUIElementSetAttributeValue(axApp, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
            if !activated {
                openViaWorkspace()
            } else {
                DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(45)) {
                    if NSWorkspace.shared.frontmostApplication?.processIdentifier != targetPid {
                        openViaWorkspace()
                    } else {
                        raiseWindow()
                    }
                }
            }
        }
    }

    @MainActor func closeWindow() {
        if let localNumber, let window = NSApp.window(withWindowNumber: localNumber) {
            window.performClose(nil)
            return
        }
        if let element, let closeBtn = attribute(element, kAXCloseButtonAttribute),
           CFGetTypeID(closeBtn) == AXUIElementGetTypeID() {
            AXUIElementPerformAction(closeBtn as! AXUIElement, kAXPressAction as CFString)
            return
        }
        NSRunningApplication(processIdentifier: pid)?.terminate()
    }

    @MainActor func toggleMinimize() {
        if let localNumber, let window = NSApp.window(withWindowNumber: localNumber) {
            if window.isMiniaturized { window.deminiaturize(nil) } else { window.miniaturize(nil) }
            return
        }
        guard let element else { return }
        let minimized = attribute(element, kAXMinimizedAttribute) as? Bool ?? false
        if !minimized, let minBtn = attribute(element, kAXMinimizeButtonAttribute),
           CFGetTypeID(minBtn) == AXUIElementGetTypeID(),
           AXUIElementPerformAction(minBtn as! AXUIElement, kAXPressAction as CFString) == .success {
            return
        }
        AXUIElementSetAttributeValue(element, kAXMinimizedAttribute as CFString, (!minimized) as CFBoolean)
    }

    @MainActor func toggleZoomOrFullScreen() {
        if let localNumber, let window = NSApp.window(withWindowNumber: localNumber) {
            window.toggleFullScreen(nil)
            return
        }
        guard let element else { return }
        let currentFS = isFullScreenAXWindow(element)
        if AXUIElementSetAttributeValue(element, "AXFullScreen" as CFString, (!currentFS) as CFBoolean) == .success {
            return
        }
        if let zoomBtn = attribute(element, kAXZoomButtonAttribute),
           CFGetTypeID(zoomBtn) == AXUIElementGetTypeID() {
            AXUIElementPerformAction(zoomBtn as! AXUIElement, kAXPressAction as CFString)
        }
    }

    @MainActor func forceQuitApp() {
        if pid == getpid() {
            NSApp.terminate(nil)
            return
        }
        if NSRunningApplication(processIdentifier: pid)?.forceTerminate() != true {
            kill(pid, SIGKILL)
        }
    }
}

@MainActor final class WindowSwitcher: NSObject {
    static let shared = WindowSwitcher()
    private let defaults = UserDefaults.standard
    private let modeKey = "MarkeWindowSwitcher"
    private let previewKey = "MarkeWindowPreviews"
    private var scope: SwitchScope { SwitchScope(rawValue: defaults.integer(forKey: modeKey)) ?? .off }
    private var tap: CFMachPort?
    private var source: CFRunLoopSource?
    private var panel: NSPanel?
    private var previews: Task<Void, Never>?
    private var snapshotTask: Task<Void, Never>?
    private var activationObserver: NSObjectProtocol?
    private var spaceObserver: NSObjectProtocol?
    private var session: UUID?
    private var loading = false
    private var released = false
    private var showGrid = false
    private var all = [SwitchTarget]()
    private var filtered = [SwitchTarget]()
    private var selection = SwitchSelection()
    private var columns = 1
    private var eaten = Set<Int>()
    private var saveHandler: (@convention(c) (Int32, Bool) -> Void)?
    private var fullSnapshots = [CGWindowID: NSImage]()
    private var stripSnapshots = [CGWindowID: NSImage]()

    func registerSaveHandler(_ handler: @escaping @convention(c) (Int32, Bool) -> Void) {
        saveHandler = handler
    }

    func configure(mode: Int, previews: Bool) {
        let clamped = max(0, min(2, mode))
        defaults.set(clamped, forKey: modeKey)
        defaults.set(previews, forKey: previewKey)
        install()
    }

    func install() {
        cancel()
        stopSnapshotWatcher()
        if let source { CFRunLoopRemoveSource(CFRunLoopGetMain(), source, .commonModes) }
        if let tap { CFMachPortInvalidate(tap) }
        tap = nil
        source = nil
        eaten.removeAll()
        guard scope != .off, geteuid() != 0, AXIsProcessTrusted() else {
            fullSnapshots.removeAll()
            stripSnapshots.removeAll()
            return
        }
        let mask = [CGEventType.keyDown, .keyUp, .flagsChanged].reduce(CGEventMask(0)) {
            $0 | (1 << $1.rawValue)
        }
        tap = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .headInsertEventTap,
            options: .defaultTap, eventsOfInterest: mask, callback: { _, type, event, _ in
                // The source is attached only to the main run loop.
                let handled = MainActor.assumeIsolated { WindowSwitcher.shared.handle(type, event) }
                return handled ? nil : Unmanaged.passUnretained(event)
            }, userInfo: nil)
        if let tap {
            source = CFMachPortCreateRunLoopSource(nil, tap, 0)
            CFRunLoopAddSource(CFRunLoopGetMain(), source, .commonModes)
            CGEvent.tapEnable(tap: tap, enable: true)
            startSnapshotWatcher()
            Task { @MainActor in await SwitchTarget.warmDesktopCache() }
        }
    }

    func options() {
        let alert = NSAlert()
        alert.messageText = "Window Switcher"
        alert.informativeText = """
        Hold Option and press Tab to cycle through windows. Shift reverses direction. Type to filter, press 1–9 to jump, or Escape to cancel.

        Active windows show foreground windows across Desktop, Stage Manager, and Full Screen Spaces. Background adds minimized windows, hidden apps, and windows on other Spaces.

        Switching needs Accessibility. Window previews optionally use Screen Recording.
        """
        let menu = NSPopUpButton(frame: .zero)
        menu.addItems(withTitles: ["Off", "Active windows only", "Active + background windows"])
        menu.selectItem(at: scope.rawValue)
        let preview = NSButton(checkboxWithTitle: "Show window previews", target: nil, action: nil)
        preview.state = (defaults.object(forKey: previewKey) as? Bool ?? true) ? .on : .off
        let stack = NSStackView(views: [menu, preview])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.frame = NSRect(x: 0, y: 0, width: 310, height: 58)
        alert.accessoryView = stack
        alert.addButton(withTitle: "Save")
        alert.addButton(withTitle: "Cancel")
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        let chosenMode = menu.indexOfSelectedItem
        let showPreviews = preview.state == .on
        configure(mode: chosenMode, previews: showPreviews)
        saveHandler?(Int32(chosenMode), showPreviews)
        guard scope != .off else { return }
        if tap == nil {
            let notice = NSAlert()
            notice.messageText = "Option-Tab is unavailable"
            notice.informativeText = geteuid() == 0 ? "Run Marke as your regular user." :
                "Allow Marke in Privacy & Security → Accessibility. If it’s missing, click + and choose the Marke app selected in Finder. Then reopen Marke or save these settings again."
            if geteuid() != 0 {
                notice.addButton(withTitle: "Open Accessibility")
                notice.addButton(withTitle: "Later")
            }
            if notice.runModal() == .alertFirstButtonReturn, geteuid() != 0,
               let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility") {
                // Request access only after the user chooses Open Accessibility.
                let key = kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String
                _ = AXIsProcessTrustedWithOptions([key: true] as CFDictionary)
                NSWorkspace.shared.activateFileViewerSelecting([Bundle.main.bundleURL])
                NSWorkspace.shared.open(url)
            }
        } else if showPreviews && !CGPreflightScreenCaptureAccess() {
            CGRequestScreenCaptureAccess()
        }
    }

    private func handle(_ type: CGEventType, _ event: CGEvent) -> Bool {
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            cancel()
            eaten.removeAll()
            if let tap { CGEvent.tapEnable(tap: tap, enable: true) }
            return false
        }
        let code = Int(event.getIntegerValueField(.keyboardEventKeycode))
        if type == .keyUp { return eaten.remove(code) != nil }
        if type == .flagsChanged {
            if !event.flags.contains(.maskAlternate) && session != nil { finish() }
            return false
        }
        guard event.flags.contains(.maskAlternate),
              event.flags.intersection([.maskControl, .maskCommand]).isEmpty else {
            if session != nil && !released { cancel() }
            return false
        }
        if code == 48 {
            if session == nil || released { begin() }
            move(event.flags.contains(.maskShift) ? -1 : 1)
        } else {
            guard session != nil && !released else { return false }
            switch code {
            case 53: cancel()
            case 36, 76: finish()
            case 123: move(-1)
            case 124: move(1)
            case 125: move(columns)
            case 126: move(-columns)
            case 51:
                if !selection.query.isEmpty { selection.query.removeLast(); filter() }
            default:
                guard let value = NSEvent(cgEvent: event)?.characters(byApplyingModifiers: []),
                      value.count == 1, let char = value.first,
                      char.isLetter || char.isNumber || char == " " else { return false }
                if selection.query.isEmpty, let number = Int(value), number > 0 {
                    if loading || number <= filtered.count { selection.index = number - 1; finish() }
                } else {
                    selection.query += value
                    filter()
                }
            }
        }
        eaten.insert(code)
        return true
    }

    private func begin() {
        cancel()
        let id = UUID()
        session = id
        loading = true
        let mode = scope
        Task {
            await captureOnScreenSnapshots(onlyFrontmost: true, includeStrips: false)
        }
        Task {
            let targets = await SwitchTarget.list(mode)
            guard session == id else { return }
            all = targets
            loading = false
            filter(reset: false)
            if released { finish() }
        }
        Task {
            try? await Task.sleep(for: .milliseconds(90))
            guard session == id && !released else { return }
            showGrid = true
            draw()
        }
    }

    private func move(_ step: Int) {
        if loading { selection.index += step; return }
        selection.move(step, count: filtered.count)
        draw()
    }

    private func filter(reset: Bool = true) {
        if reset { selection.index = 0 }
        filtered = all.filter { selection.matches($0.name + " " + $0.title) }
        if !loading { move(0) }
    }

    private func finish() {
        if loading { released = true; return }
        let target = filtered.indices.contains(selection.index) ? filtered[selection.index] : nil
        cancel()
        DispatchQueue.main.async { target?.focus() }
    }

    private func cancel() {
        session = nil
        loading = false
        released = false
        showGrid = false
        selection = SwitchSelection()
        filtered.removeAll()
        all.removeAll()
        previews?.cancel()
        previews = nil
        images.removeAll()
        imageViews.removeAll()
        panel?.orderOut(nil)
        panel?.contentView = nil
    }

    @objc private func pick(_ button: NSButton) {
        selection.index = button.tag
        finish()
    }

    private var images = [CGWindowID: NSImage]()
    private var imageViews = [CGWindowID: NSImageView]()

    private func headerText() -> String? {
        if !selection.query.isEmpty || filtered.isEmpty {
            return (filtered.isEmpty ? "No windows  " : "Filter  ") + selection.query
        }
        let fgCount = filtered.filter { $0.tier == .foreground }.count
        let bgCount = filtered.count - fgCount
        if bgCount > 0 {
            return "Foreground (\(fgCount))  ·  Background (\(bgCount))"
        }
        return "Foreground (\(fgCount))"
    }

    private func activeDisplay() -> NSScreen? {
        if let frontFrame = filtered.first?.frame,
           let mainHeight = NSScreen.screens.first?.frame.height {
            let center = NSPoint(x: frontFrame.midX, y: mainHeight - frontFrame.midY)
            if let match = NSScreen.screens.first(where: { $0.frame.contains(center) }) {
                return match
            }
        }
        return NSScreen.screens.first(where: { $0.frame.contains(NSEvent.mouseLocation) })
            ?? NSScreen.main
    }

    private func draw() {
        guard showGrid, !loading, !released, let display = activeDisplay() else { return }
        let area = display.visibleFrame
        let header = headerText()
        let grid = SwitchGrid(area: area.size, frames: filtered.map { $0.frame ?? $0.screen?.frame },
                              index: selection.index, searching: header != nil)
        columns = grid.columns
        let size = grid.size
        let x = max(area.minX, min(area.maxX - size.width, area.midX - size.width / 2))
        let y = max(area.minY, min(area.maxY - size.height, area.midY - size.height / 2))
        let frame = NSRect(x: x, y: y, width: size.width, height: size.height)
        let overlay = panel ?? NSPanel(contentRect: frame, styleMask: [.borderless, .nonactivatingPanel],
                                      backing: .buffered, defer: false)
        panel = overlay
        overlay.isOpaque = false
        overlay.backgroundColor = .clear
        overlay.hasShadow = true
        overlay.level = .popUpMenu
        overlay.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        overlay.acceptsMouseMovedEvents = true
        overlay.setFrame(frame, display: false)
        let root = NSVisualEffectView(frame: NSRect(origin: .zero, size: size))
        root.appearance = NSAppearance(named: .darkAqua)
        root.state = .active
        root.material = .hudWindow
        root.blendingMode = .behindWindow
        root.wantsLayer = true
        root.layer?.cornerRadius = 24
        root.layer?.masksToBounds = true
        root.layer?.borderWidth = 1
        root.layer?.borderColor = NSColor.white.withAlphaComponent(0.14).cgColor
        overlay.contentView = root
        func label(_ text: String, _ frame: NSRect, alpha: CGFloat = 1, size: CGFloat = 13,
                   weight: NSFont.Weight = .medium) {
            let field = NSTextField(labelWithString: text)
            field.frame = frame
            field.font = .systemFont(ofSize: size, weight: weight)
            field.lineBreakMode = .byTruncatingTail
            field.textColor = NSColor.white.withAlphaComponent(alpha)
            root.addSubview(field)
        }
        if let header {
            label(header, NSRect(x: 24, y: size.height - 36, width: size.width - 48, height: 20),
                  alpha: !selection.query.isEmpty || filtered.isEmpty ? 1 : 0.72,
                  size: 12, weight: .semibold)
        }
        imageViews.removeAll()
        for (i, rect) in grid.tiles {
            let item = filtered[i]
            let isBackground = item.tier == .background
            let icon = NSRunningApplication(processIdentifier: item.pid)?.icon
            let heading = item.title.isEmpty ? item.name : item.title
            let badge = NSImageView(frame: NSRect(x: rect.minX + 10, y: rect.maxY - 28, width: 20, height: 20))
            badge.image = icon
            badge.alphaValue = isBackground ? 0.65 : 1.0
            root.addSubview(badge)
            label(heading, NSRect(x: rect.minX + 36, y: rect.maxY - 28, width: rect.width - 46, height: 18),
                  alpha: isBackground ? 0.72 : 1.0)
            let previewRect = NSRect(x: rect.minX + 9, y: rect.minY + 10,
                                     width: rect.width - 18, height: rect.height - 46)
            let view = NSImageView(frame: previewRect)
            view.wantsLayer = true
            view.layer?.cornerRadius = 6
            view.layer?.masksToBounds = true
            view.layer?.minificationFilter = .trilinear
            view.layer?.magnificationFilter = .trilinear
            if let id = item.screen?.id, let image = images[id] ?? fullSnapshots[id] ?? stripSnapshots[id] {
                view.imageScaling = .scaleProportionallyUpOrDown
                view.imageAlignment = .alignCenter
                view.image = image
            } else {
                view.imageScaling = .scaleProportionallyDown
                view.imageAlignment = .alignCenter
                view.image = icon
            }
            view.alphaValue = isBackground ? 0.55 : 1.0
            if let id = item.screen?.id {
                imageViews[id] = view
            }
            root.addSubview(view)
            if !item.status.isEmpty {
                let pill = NSTextField(labelWithString: item.status)
                pill.font = .systemFont(ofSize: 10, weight: .semibold)
                pill.textColor = NSColor.white.withAlphaComponent(0.9)
                pill.alignment = .center
                pill.wantsLayer = true
                pill.layer?.backgroundColor = NSColor.black.withAlphaComponent(0.65).cgColor
                pill.layer?.cornerRadius = 6
                pill.layer?.masksToBounds = true
                let pillWidth = min(rect.width - 20, pill.intrinsicContentSize.width + 14)
                pill.frame = NSRect(x: rect.maxX - pillWidth - 12, y: rect.minY + 14,
                                    width: pillWidth, height: 18)
                root.addSubview(pill)
            }
            let click = SwitchTile(frame: rect, appName: item.name)
            click.target = self
            click.action = #selector(pick)
            click.tag = i
            click.selectedTile = i == selection.index
            click.onWindowAction = { [weak self] kind in
                self?.performTileAction(index: i, kind: kind)
            }
            click.toolTip = [item.name, item.title, item.status].filter { !$0.isEmpty }.joined(separator: " · ")
            click.setAccessibilityLabel(click.toolTip)
            root.addSubview(click)
        }
        overlay.orderFrontRegardless()
        loadPreviews()
    }

    private func performTileAction(index: Int, kind: TileActionKind) {
        guard filtered.indices.contains(index) else { return }
        let target = filtered[index]
        switch kind {
        case .close: target.closeWindow()
        case .minimize: target.toggleMinimize()
        case .zoom: target.toggleZoomOrFullScreen()
        case .forceQuit: target.forceQuitApp()
        }
        let activeSession = session
        let mode = scope
        Task {
            try? await Task.sleep(for: .milliseconds(180))
            guard session == activeSession, !released else { return }
            let targets = await SwitchTarget.list(mode)
            guard session == activeSession, !released else { return }
            all = targets
            filter(reset: false)
        }
    }

    private func stopSnapshotWatcher() {
        snapshotTask?.cancel()
        snapshotTask = nil
        if let activationObserver {
            NSWorkspace.shared.notificationCenter.removeObserver(activationObserver)
            self.activationObserver = nil
        }
        if let spaceObserver {
            NSWorkspace.shared.notificationCenter.removeObserver(spaceObserver)
            self.spaceObserver = nil
        }
    }

    private func startSnapshotWatcher() {
        guard scope != .off, defaults.bool(forKey: previewKey), CGPreflightScreenCaptureAccess() else { return }
        stopSnapshotWatcher()
        let center = NSWorkspace.shared.notificationCenter
        let scheduleCapture: @Sendable () -> Void = {
            Task { @MainActor in
                await SwitchTarget.warmDesktopCache()
                try? await Task.sleep(for: .milliseconds(200))
                await WindowSwitcher.shared.captureOnScreenSnapshots(onlyFrontmost: false, includeStrips: false)
                try? await Task.sleep(for: .milliseconds(550))
                await WindowSwitcher.shared.captureOnScreenSnapshots(onlyFrontmost: false, includeStrips: false)
            }
        }
        activationObserver = center.addObserver(
            forName: NSWorkspace.didActivateApplicationNotification,
            object: nil,
            queue: .main
        ) { _ in scheduleCapture() }
        spaceObserver = center.addObserver(
            forName: NSWorkspace.activeSpaceDidChangeNotification,
            object: nil,
            queue: .main
        ) { _ in scheduleCapture() }
        snapshotTask = Task {
            // Pre-warm all on-screen windows concurrently at launch so Stage Manager tiles
            // already have a preview on the very first Option-Tab press.
            await SwitchTarget.warmDesktopCache()
            await captureOnScreenSnapshots(onlyFrontmost: false, includeStrips: true)
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(1.5))
                guard !Task.isCancelled else { return }
                if session == nil {
                    await captureOnScreenSnapshots(onlyFrontmost: false, includeStrips: false)
                }
            }
        }
    }

    private func isFullSize(_ window: SCWindow, axSize: CGSize?) -> Bool {
        guard window.isOnScreen, window.frame.width >= 260, window.frame.height >= 160 else {
            return false
        }
        if let axSize, axSize.width > 0 {
            return window.frame.width >= axSize.width * 0.65
        }
        return true
    }

    private func captureWindow(_ window: SCWindow, targetSize: CGSize) async -> NSImage? {
        guard window.frame.width > 0, window.frame.height > 0 else { return nil }
        let config = SCStreamConfiguration()
        let scale = min(2.0, min(targetSize.width / window.frame.width,
                                 targetSize.height / window.frame.height))
        config.width = max(2, Int(window.frame.width * scale))
        config.height = max(2, Int(window.frame.height * scale))
        config.scalesToFit = true
        if #available(macOS 14.0, *) { config.captureResolution = .best }
        config.showsCursor = false
        config.ignoreShadowsSingleWindow = true
        let filter = SCContentFilter(desktopIndependentWindow: window)
        guard let shot = try? await SCScreenshotManager.captureImage(contentFilter: filter,
            configuration: config), Self.hasVisiblePixels(shot) else { return nil }
        return NSImage(cgImage: shot, size: .zero)
    }

    private static func hasVisiblePixels(_ image: CGImage) -> Bool {
        let w = image.width, h = image.height
        guard w > 0, h > 0,
              let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8,
                                  bytesPerRow: w * 4, space: CGColorSpaceCreateDeviceRGB(),
                                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return true }
        ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        guard let ptr = ctx.data?.bindMemory(to: UInt8.self, capacity: w * h * 4) else { return true }
        let stepX = max(1, w / 8), stepY = max(1, h / 8)
        for y in stride(from: 0, to: h, by: stepY) {
            for x in stride(from: 0, to: w, by: stepX) {
                if ptr[(y * w + x) * 4 + 3] > 8 { return true }
            }
        }
        return false
    }

    private func captureOnScreenSnapshots(onlyFrontmost: Bool, includeStrips: Bool) async {
        guard scope != .off, defaults.bool(forKey: previewKey), CGPreflightScreenCaptureAccess(),
              let content = try? await SCShareableContent.excludingDesktopWindows(true,
                  onScreenWindowsOnly: false) else { return }
        let frontPid = NSWorkspace.shared.frontmostApplication?.processIdentifier
        let liveIDs = Set(content.windows.filter { $0.windowLayer == 0 }.map(\.windowID))
        fullSnapshots = fullSnapshots.filter { liveIDs.contains($0.key) }
        stripSnapshots = stripSnapshots.filter { liveIDs.contains($0.key) }

        var jobs = [Task<(CGWindowID, Bool, NSImage?), Never>]()
        for window in content.windows where window.windowLayer == 0 && window.isOnScreen {
            let full = isFullSize(window, axSize: nil)
            if !full && (!includeStrips || fullSnapshots[window.windowID] != nil) { continue }
            if onlyFrontmost && window.owningApplication?.processID != frontPid { continue }
            if window.owningApplication?.applicationName == "WindowManager" { continue }
            let target = full ? CGSize(width: 1920, height: 1200) : CGSize(width: 640, height: 420)
            jobs.append(Task { @MainActor in
                (window.windowID, full, await self.captureWindow(window, targetSize: target))
            })
        }
        for job in jobs {
            if Task.isCancelled { return }
            let (id, full, image) = await job.value
            if let image {
                if full { fullSnapshots[id] = image }
                else if fullSnapshots[id] == nil { stripSnapshots[id] = image }
            }
        }
    }

    private func loadPreviews() {
        guard previews == nil, defaults.bool(forKey: previewKey), CGPreflightScreenCaptureAccess(),
              !imageViews.isEmpty else { return }
        let axSizes: [CGWindowID: CGSize] = Dictionary(
            filtered.compactMap { item in
                guard let id = item.screen?.id, let frame = item.frame else { return nil }
                return (id, frame.size)
            },
            uniquingKeysWith: { first, _ in first }
        )
        previews = Task {
            defer { if !Task.isCancelled { previews = nil } }
            guard let content = try? await SCShareableContent.excludingDesktopWindows(true,
                    onScreenWindowsOnly: false) else { return }
            let windowsByID = Dictionary(
                content.windows.filter { $0.windowLayer == 0 }.map { ($0.windowID, $0) },
                uniquingKeysWith: { first, _ in first }
            )
            // Capture all visible tiles concurrently so previews appear together immediately.
            while !Task.isCancelled && !imageViews.isEmpty {
                var jobs = [Task<Void, Never>]()
                for (id, view) in imageViews {
                    guard let window = windowsByID[id], window.frame.width > 0,
                          window.frame.height > 0 else { continue }
                    let fullSize = isFullSize(window, axSize: axSizes[id])
                    if !fullSize, let cached = fullSnapshots[id] {
                        images[id] = cached
                        view.imageScaling = .scaleProportionallyUpOrDown
                        view.imageAlignment = .alignCenter
                        view.image = cached
                        continue
                    }
                    if !window.isOnScreen, let cached = fullSnapshots[id] {
                        images[id] = cached
                        view.imageScaling = .scaleProportionallyUpOrDown
                        view.imageAlignment = .alignCenter
                        view.image = cached
                        continue
                    }
                    let target = CGSize(width: max(1280, view.bounds.width * 2.5),
                                        height: max(800, view.bounds.height * 2.5))
                    jobs.append(Task { @MainActor in
                        guard let image = await self.captureWindow(window, targetSize: target),
                              !Task.isCancelled else { return }
                        if fullSize { self.fullSnapshots[id] = image }
                        else if self.fullSnapshots[id] == nil { self.stripSnapshots[id] = image }
                        self.images[id] = image
                        if let currentView = self.imageViews[id] {
                            currentView.imageScaling = .scaleProportionallyUpOrDown
                            currentView.imageAlignment = .alignCenter
                            currentView.image = image
                        }
                    })
                }
                for job in jobs { await job.value }
                try? await Task.sleep(for: .milliseconds(900))
            }
        }
    }
}

private enum TileActionKind: Int {
    case close = 0, minimize, zoom, forceQuit
}

private final class TileActionButton: NSButton {
    var onPress: (() -> Void)?

    init(symbol: String, color: NSColor, tip: String, frame: NSRect) {
        super.init(frame: frame)
        title = ""
        isBordered = false
        wantsLayer = true
        layer?.cornerRadius = frame.height / 2
        layer?.backgroundColor = color.cgColor
        let img = NSImage(systemSymbolName: symbol, accessibilityDescription: tip)?
            .withSymbolConfiguration(.init(pointSize: 8.5, weight: .bold))
        image = img
        contentTintColor = NSColor.black.withAlphaComponent(0.75)
        imagePosition = .imageOnly
        toolTip = tip
        setAccessibilityLabel(tip)
        target = self
        action = #selector(pressed)
    }

    required init?(coder: NSCoder) { nil }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    @objc private func pressed() { onPress?() }
}

private final class SwitchTile: NSButton {
    var selectedTile = false { didSet { needsDisplay = true } }
    var onWindowAction: ((TileActionKind) -> Void)?
    private var hovered = false {
        didSet {
            actionBar.isHidden = !hovered
            needsDisplay = true
        }
    }
    private var tracking: NSTrackingArea?
    private let actionBar = NSView()

    init(frame: NSRect, appName: String) {
        super.init(frame: frame)
        isBordered = false
        title = ""
        let barW: CGFloat = 92
        let barH: CGFloat = 22
        actionBar.frame = NSRect(x: max(4, frame.width - barW - 6), y: max(4, frame.height - barH - 6),
                                 width: barW, height: barH)
        actionBar.wantsLayer = true
        actionBar.layer?.cornerRadius = 11
        actionBar.layer?.backgroundColor = NSColor(white: 0.08, alpha: 0.88).cgColor
        actionBar.layer?.borderWidth = 1
        actionBar.layer?.borderColor = NSColor.white.withAlphaComponent(0.16).cgColor
        actionBar.isHidden = true

        let specs: [(TileActionKind, String, NSColor, String)] = [
            (.close, "xmark", NSColor(srgbRed: 1.0, green: 0.37, blue: 0.34, alpha: 1), "Close Window"),
            (.minimize, "minus", NSColor(srgbRed: 1.0, green: 0.74, blue: 0.18, alpha: 1), "Minimize Window"),
            (.zoom, "arrow.up.left.and.arrow.down.right", NSColor(srgbRed: 0.16, green: 0.78, blue: 0.25, alpha: 1), "Full Screen / Zoom"),
            (.forceQuit, "power", NSColor(srgbRed: 1.0, green: 0.27, blue: 0.23, alpha: 1), "Force Quit \(appName)")
        ]
        for (idx, spec) in specs.enumerated() {
            let btn = TileActionButton(
                symbol: spec.1,
                color: spec.2,
                tip: spec.3,
                frame: NSRect(x: 5 + idx * 21, y: 3, width: 16, height: 16)
            )
            if spec.0 == .forceQuit {
                btn.contentTintColor = .white
            }
            btn.onPress = { [weak self] in self?.onWindowAction?(spec.0) }
            actionBar.addSubview(btn)
        }
        addSubview(actionBar)
    }

    required init?(coder: NSCoder) { nil }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let tracking { removeTrackingArea(tracking) }
        let area = NSTrackingArea(rect: bounds, options: [.activeAlways, .mouseEnteredAndExited, .inVisibleRect],
                                  owner: self, userInfo: nil)
        addTrackingArea(area)
        tracking = area
        if let window {
            let pt = convert(window.mouseLocationOutsideOfEventStream, from: nil)
            hovered = bounds.contains(pt)
        }
    }

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func mouseEntered(with event: NSEvent) { hovered = true }
    override func mouseExited(with event: NSEvent) { hovered = false }

    override func draw(_ dirtyRect: NSRect) {
        guard selectedTile || hovered else { return }
        let outline = NSBezierPath(roundedRect: bounds.insetBy(dx: 1.5, dy: 1.5), xRadius: 13, yRadius: 13)
        let blue = NSColor(srgbRed: 0.04, green: 0.48, blue: 1, alpha: 1)
        blue.withAlphaComponent(selectedTile ? 0.10 : 0.05).setFill()
        outline.fill()
        blue.withAlphaComponent(selectedTile ? 1 : 0.72).setStroke()
        outline.lineWidth = selectedTile ? 2.5 : 2
        outline.stroke()
    }
}

struct SwitchGrid {
    let columns: Int
    let size: CGSize
    let tiles: [(Int, CGRect)]

    init(area: CGSize, frames: [CGRect?], index: Int, searching: Bool) {
        let maxWidth = floor(area.width * 0.92) - 40
        let header: CGFloat = searching || frames.isEmpty ? 32 : 0
        let maxHeight = floor(area.height * 0.86) - 40 - header
        let count = max(1, frames.count)
        let cols = min(count, max(1, min(Int(maxWidth / 172), Int(ceil(sqrt(Double(count) * 1.65))))))
        columns = cols
        let rows = max(1, min((count + cols - 1) / cols, Int(maxHeight / 150)))
        let start = index / (cols * rows) * cols * rows
        let end = min(frames.count, start + cols * rows)
        let height = floor(min(360, maxHeight / CGFloat(rows), maxWidth / CGFloat(cols) / 1.24,
                               max(180, area.height * 0.30)))
        let widths: [CGFloat] = frames[start..<end].map { frame in
            guard let frame, frame.height > 0 else { return height - 20 }
            return min(height * 1.56, max(height * 1.12, (height - 46) * frame.width / frame.height + 18))
        }
        let lines = stride(from: 0, to: widths.count, by: cols).map { $0..<min($0 + cols, widths.count) }
        let sums = lines.map { widths[$0].reduce(0, +) }
        let scale = min(1, maxWidth / max(1, sums.max() ?? 0))
        let width = max(320, ceil((sums.max() ?? 0) * scale) + 40)
        size = CGSize(width: width, height: CGFloat(lines.count) * height + 40 + header)
        var result = [(Int, CGRect)]()
        for (row, line) in lines.enumerated() {
            var x = (width - sums[row] * scale) / 2
            let y = 20 + CGFloat(lines.count - 1 - row) * height
            for i in line {
                let w = widths[i] * scale
                result.append((start + i, CGRect(x: x, y: y, width: w, height: height).insetBy(dx: 1, dy: 1)))
                x += w
            }
        }
        tiles = result
    }
}

@MainActor @_cdecl("marke_window_switcher")
func switcherOptions() {
    DispatchQueue.main.async { WindowSwitcher.shared.options() }
}

@MainActor @_cdecl("marke_configure_switcher")
func configureSwitcher(_ mode: Int32, _ previews: Bool) {
    WindowSwitcher.shared.configure(mode: Int(mode), previews: previews)
}

@MainActor @_cdecl("marke_switcher_accessible")
func switcherAccessible() -> Bool {
    AXIsProcessTrusted()
}

@MainActor @_cdecl("marke_switcher_callback")
func switcherCallback(_ handler: @escaping @convention(c) (Int32, Bool) -> Void) {
    WindowSwitcher.shared.registerSaveHandler(handler)
}
