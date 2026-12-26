import AppKit
import ApplicationServices
import ScreenCaptureKit

enum SwitchScope: Int {
    case off, active, all

    // Stage Manager can move an open window off screen or transform its frame.
    // A matching compositor record is useful for previews, never for membership.
    func includes(minimized: Bool, hidden: Bool) -> Bool {
        self == .all || (self == .active && !minimized && !hidden)
    }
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

// AX has no public window-number attribute. Match each window record only once,
// in front-to-back order, even when several windows have identical bounds.
struct ScreenWindow {
    let id: CGWindowID
    let frame: CGRect
    let rank: Int
    let title: String?

    static func inventory() -> [pid_t: [ScreenWindow]] {
        let list = CGWindowListCopyWindowInfo([.excludeDesktopElements], 0)
            as? [[String: Any]] ?? []
        var result = [pid_t: [ScreenWindow]]()
        for (rank, info) in list.enumerated() {
            guard info[kCGWindowLayer as String] as? Int == 0,
                  let id = info[kCGWindowNumber as String] as? CGWindowID,
                  let pid = info[kCGWindowOwnerPID as String] as? pid_t,
                  let bounds = info[kCGWindowBounds as String] as? NSDictionary,
                  let frame = CGRect(dictionaryRepresentation: bounds) else { continue }
            result[pid, default: []].append(.init(id: id, frame: frame, rank: rank,
                title: info[kCGWindowName as String] as? String))
        }
        return result
    }

    static func take(_ windows: inout [Self], frame: CGRect, title: String) -> Self? {
        let candidates = windows.indices.filter {
            let other = windows[$0].frame
            return abs(other.minX - frame.minX) <= 2 && abs(other.minY - frame.minY) <= 2
                && abs(other.width - frame.width) <= 2 && abs(other.height - frame.height) <= 2
        }
        if let i = candidates.first(where: { windows[$0].title == title }) {
            return windows.remove(at: i)
        }
        // Stage Manager's thumbnail can differ in both size and position.
        if !title.isEmpty {
            let named = windows.indices.filter { windows[$0].title == title }
            if named.count == 1 { return windows.remove(at: named[0]) }
        }
        guard let i = candidates.first(where: { title.isEmpty || (windows[$0].title ?? "").isEmpty }) else { return nil }
        return windows.remove(at: i)
    }
}

private struct SwitchTarget: @unchecked Sendable {
    let pid: pid_t
    let name: String
    let title: String
    let screen: ScreenWindow?
    let status: String
    let element: AXUIElement?
    let localNumber: Int?

    static func collect(pid: pid_t, name: String, hidden: Bool, records: [ScreenWindow],
                        scope: SwitchScope) -> [Self] {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.15)
        guard let windows = attribute(app, kAXWindowsAttribute) as? [AXUIElement] else { return [] }
        var remaining = records
        var result = [Self]()
        for window in windows {
            AXUIElementSetMessagingTimeout(window, 0.15)
            let role = attribute(window, kAXSubroleAttribute) as? String
            guard role == kAXStandardWindowSubrole || role == kAXDialogSubrole else { continue }
            let minimized = attribute(window, kAXMinimizedAttribute) as? Bool ?? false
            guard scope.includes(minimized: minimized, hidden: hidden) else { continue }
            let title = attribute(window, kAXTitleAttribute) as? String ?? ""
            var screen: ScreenWindow?
            if !hidden && !minimized,
               let position = attribute(window, kAXPositionAttribute),
               let size = attribute(window, kAXSizeAttribute),
               CFGetTypeID(position) == AXValueGetTypeID(), CFGetTypeID(size) == AXValueGetTypeID() {
                var frame = CGRect.zero
                if AXValueGetValue(position as! AXValue, .cgPoint, &frame.origin),
                   AXValueGetValue(size as! AXValue, .cgSize, &frame.size) {
                    screen = ScreenWindow.take(&remaining, frame: frame, title: title)
                }
            }
            result.append(Self(pid: pid, name: name, title: title, screen: screen,
                status: minimized ? "Minimized" : hidden ? "Hidden" : "",
                element: window, localNumber: nil))
        }
        return result
    }

    @MainActor static func list(_ scope: SwitchScope) async -> [Self] {
        let records = ScreenWindow.inventory()
        let front = NSWorkspace.shared.frontmostApplication?.processIdentifier
        var result = [Self]()
        for window in NSApp.windows where !(window is NSPanel) && window.level == .normal {
            let number = window.windowNumber
            let screen = records[getpid()]?.first { Int($0.id) == number }
            guard number > 0, window.isVisible || window.isMiniaturized || NSApp.isHidden,
                  scope.includes(minimized: window.isMiniaturized,
                                 hidden: NSApp.isHidden) else { continue }
            result.append(Self(pid: getpid(), name: "Marke", title: window.title, screen: screen,
                status: window.isMiniaturized ? "Minimized" : NSApp.isHidden ? "Hidden" : "",
                element: nil, localNumber: number))
        }
        await withTaskGroup(of: [Self].self) { group in
            for app in NSWorkspace.shared.runningApplications where app.activationPolicy == .regular {
                let pid = app.processIdentifier, hidden = app.isHidden
                let frames = records[pid] ?? []
                guard pid > 0, pid != getpid(), scope.includes(minimized: false, hidden: hidden) else { continue }
                let name = app.localizedName ?? "Application"
                group.addTask {
                    Self.collect(pid: pid, name: name, hidden: hidden, records: frames, scope: scope)
                }
            }
            for await items in group { result += items }
        }
        // The first Tab advances one slot. Keep the front application's first
        // window at slot zero even when it has no matching preview.
        result.sort {
            ($0.screen?.rank ?? Int.max, $0.name, $0.title) < ($1.screen?.rank ?? Int.max, $1.name, $1.title)
        }
        if let index = result.firstIndex(where: { $0.pid == front }), index > 0 {
            let current = result.remove(at: index)
            result.insert(current, at: 0)
        }
        return result
    }

    @MainActor func focus() {
        if let localNumber, let window = NSApp.window(withWindowNumber: localNumber) {
            NSApp.unhide(nil)
            window.deminiaturize(nil)
            NSApp.activate(ignoringOtherApps: true)
            window.makeKeyAndOrderFront(nil)
            return
        }
        guard let element, let app = NSRunningApplication(processIdentifier: pid),
              attribute(element, kAXRoleAttribute) != nil else { return }
        if app.isHidden { app.unhide() }
        if attribute(element, kAXMinimizedAttribute) as? Bool == true {
            AXUIElementSetAttributeValue(element, kAXMinimizedAttribute as CFString, kCFBooleanFalse)
        }
        AXUIElementSetAttributeValue(element, kAXMainAttribute as CFString, kCFBooleanTrue)
        app.activate(options: [])
        AXUIElementPerformAction(element, kAXRaiseAction as CFString)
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
    private var session: UUID?
    private var loading = false
    private var released = false
    private var showGrid = false
    private var all = [SwitchTarget]()
    private var filtered = [SwitchTarget]()
    private var selection = SwitchSelection()
    private var columns = 1
    private var eaten = Set<Int>()

    func install() {
        cancel()
        if let source { CFRunLoopRemoveSource(CFRunLoopGetMain(), source, .commonModes) }
        if let tap { CFMachPortInvalidate(tap) }
        tap = nil
        source = nil
        eaten.removeAll()
        guard scope != .off, geteuid() != 0, AXIsProcessTrusted() else { return }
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
        }
    }

    func options() {
        let alert = NSAlert()
        alert.messageText = "Window Switcher"
        alert.informativeText = """
        Hold Option and press Tab to cycle through windows. Shift reverses direction. Type to filter, press 1–9 to jump, or Escape to cancel.

        Active windows include all open windows across apps, including covered windows and the Stage Manager strip. Background adds minimized windows and hidden apps.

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
        defaults.set(menu.indexOfSelectedItem, forKey: modeKey)
        defaults.set(preview.state == .on, forKey: previewKey)
        install()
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
        } else if preview.state == .on && !CGPreflightScreenCaptureAccess() {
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

    private func draw() {
        guard showGrid, !loading, !released,
              let display = NSScreen.screens.first(where: { $0.frame.contains(NSEvent.mouseLocation) })
                    ?? NSScreen.main else { return }
        let area = display.visibleFrame
        let grid = SwitchGrid(area: area.size, frames: filtered.map { $0.screen?.frame },
                              index: selection.index, searching: !selection.query.isEmpty)
        columns = grid.columns
        let size = grid.size
        let frame = NSRect(x: area.midX - size.width / 2, y: area.midY - size.height / 2,
                           width: size.width, height: size.height)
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
        func label(_ text: String, _ frame: NSRect) {
            let field = NSTextField(labelWithString: text)
            field.frame = frame
            field.font = .systemFont(ofSize: 13, weight: .medium)
            field.lineBreakMode = .byTruncatingTail
            field.textColor = .white
            root.addSubview(field)
        }
        if !selection.query.isEmpty || filtered.isEmpty {
            let prompt = filtered.isEmpty ? "No windows  " : "Filter  "
            label(prompt + selection.query, NSRect(x: 24, y: size.height-36, width: size.width-48, height: 20))
        }
        imageViews.removeAll()
        for (i, rect) in grid.tiles {
            let item = filtered[i]
            let icon = NSRunningApplication(processIdentifier: item.pid)?.icon
            let heading = item.title.isEmpty ? item.name : item.title
            let badge = NSImageView(frame: NSRect(x: rect.minX+10, y: rect.maxY-28, width: 20, height: 20))
            badge.image = icon
            root.addSubview(badge)
            label(heading, NSRect(x: rect.minX+36, y: rect.maxY-28, width: rect.width-46, height: 18))
            let view = NSImageView(frame: NSRect(x: rect.minX+9, y: rect.minY+10,
                                                 width: rect.width-18, height: rect.height-46))
            view.imageScaling = .scaleProportionallyUpOrDown
            view.imageAlignment = .alignTop
            view.image = icon
            view.wantsLayer = true
            view.layer?.cornerRadius = 6
            view.layer?.masksToBounds = true
            if let id = item.screen?.id {
                imageViews[id] = view
                if let image = images[id] { view.image = image }
            }
            root.addSubview(view)
            let click = SwitchTile(frame: rect)
            click.target = self
            click.action = #selector(pick)
            click.tag = i
            click.selectedTile = i == selection.index
            click.toolTip = [item.name, item.title, item.status].filter { !$0.isEmpty }.joined(separator: " · ")
            click.setAccessibilityLabel(click.toolTip)
            root.addSubview(click)
        }
        overlay.orderFrontRegardless()
        loadPreviews()
    }

    private func loadPreviews() {
        guard previews == nil, defaults.bool(forKey: previewKey), CGPreflightScreenCaptureAccess(),
              !imageViews.isEmpty else { return }
        previews = Task {
            defer { if !Task.isCancelled { previews = nil } }
            guard let content = try? await SCShareableContent.excludingDesktopWindows(true,
                    onScreenWindowsOnly: false) else { return }
            let windows = content.windows.filter { $0.windowLayer == 0 }
            // Refresh only while the overlay is visible. Bound capture work to one
            // thumbnail at a time and discard all frames at the end of the session.
            while !Task.isCancelled && !imageViews.isEmpty {
                for window in windows {
                    let id = window.windowID
                    guard !Task.isCancelled else { return }
                    guard let view = imageViews[id], window.frame.width > 0,
                          window.frame.height > 0 else { continue }
                    let config = SCStreamConfiguration()
                    let scale = min(view.bounds.width / window.frame.width,
                                    view.bounds.height / window.frame.height) * 1.5
                    config.width = max(2, Int(window.frame.width * scale))
                    config.height = max(2, Int(window.frame.height * scale))
                    config.showsCursor = false
                    config.ignoreShadowsSingleWindow = true
                    let filter = SCContentFilter(desktopIndependentWindow: window)
                    guard let shot = try? await SCScreenshotManager.captureImage(contentFilter: filter,
                        configuration: config), !Task.isCancelled else { continue }
                    let image = NSImage(cgImage: shot, size: .zero)
                    images[id] = image
                    imageViews[id]?.image = image
                }
                try? await Task.sleep(for: .milliseconds(350))
            }
        }
    }
}

private final class SwitchTile: NSButton {
    var selectedTile = false { didSet { needsDisplay = true } }
    private var hovered = false { didSet { needsDisplay = true } }
    private var tracking: NSTrackingArea?

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let tracking { removeTrackingArea(tracking) }
        let area = NSTrackingArea(rect: bounds, options: [.activeAlways, .mouseEnteredAndExited, .inVisibleRect],
                                  owner: self, userInfo: nil)
        addTrackingArea(area)
        tracking = area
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
        let maxWidth = floor(area.width * 0.86) - 40
        let header: CGFloat = searching || frames.isEmpty ? 32 : 0
        let maxHeight = floor(area.height * 0.80) - 40 - header
        let count = max(1, frames.count)
        let cols = min(count, max(1, min(Int(maxWidth / 172), Int(ceil(sqrt(Double(count) * 1.65))))))
        columns = cols
        let rows = max(1, min((count + cols - 1) / cols, Int(maxHeight / 150)))
        let start = index / (cols * rows) * cols * rows
        let end = min(frames.count, start + cols * rows)
        let height = floor(min(300, maxHeight / CGFloat(rows), maxWidth / CGFloat(cols) / 1.24,
                               max(180, area.height * 0.25)))
        let widths: [CGFloat] = frames[start..<end].map { frame in
            guard let frame, frame.height > 0 else { return height - 20 }
            return min(height * 1.56, max(height * 1.12, (height-46) * frame.width / frame.height + 18))
        }
        let lines = stride(from: 0, to: widths.count, by: cols).map { $0..<min($0+cols, widths.count) }
        let sums = lines.map { widths[$0].reduce(0, +) }
        let scale = min(1, maxWidth / max(1, sums.max() ?? 0))
        let width = max(320, ceil((sums.max() ?? 0) * scale) + 40)
        size = CGSize(width: width, height: CGFloat(lines.count) * height + 40 + header)
        var result = [(Int, CGRect)]()
        for (row, line) in lines.enumerated() {
            var x = (width - sums[row] * scale) / 2
            let y = 20 + CGFloat(lines.count-1-row) * height
            for i in line {
                let w = widths[i] * scale
                result.append((start+i, CGRect(x: x, y: y, width: w, height: height).insetBy(dx: 1, dy: 1)))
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
