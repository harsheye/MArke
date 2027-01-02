import AppKit
import IOKit.hid

private struct Shortcut: Hashable {
    let key: Int
    let flags: UInt64
    static let modifiers: CGEventFlags = [.maskCommand, .maskAlternate, .maskShift, .maskControl]
    static let keys = Dictionary(uniqueKeysWithValues:
        "a s d f h g z x c v _ b q w e r y t 1 2 3 4 6 5 = 9 7 - 8 0 ] o u [ i p enter l j ' k ; \\ , / n m . tab space ` backspace"
        .split(separator: " ").enumerated().filter { $0.element != "_" }.map { (String($0.element), $0.offset) })
        .merging(["left":123, "right":124, "down":125, "up":126, "delete":117,
                  "home":115, "end":119, "pageup":116, "pagedown":121, "esc":53,
                  "f1":122,"f2":120,"f3":99,"f4":118,"f5":96,"f6":97,"f7":98,"f8":100,
                  "f9":101,"f10":109,"f11":103,"f12":111]) { first, _ in first }
    static let presets = (["a","s","c","v","x","z","f","p","o","n","t","w","r","l","d","b","i","k","=","-","0","1","2","3","4","5","6","7","8","9"].map {
        "ctrl+" + $0 + " = cmd+" + $0
    } + ["s","t","n","w","r","z","b","=","p","f","d","v","g"].map { "ctrl+shift+" + $0 + " = cmd+shift+" + $0 }
      + ["ctrl+y = cmd+shift+z", "win+tab = cmd+tab", "alt+left = cmd+[", "alt+right = cmd+]",
         "ctrl+tab = ctrl+tab", "ctrl+shift+tab = ctrl+shift+tab", "f5 = cmd+r",
         "win+shift+s = cmd+shift+4", "win+l = ctrl+cmd+q",
         "ctrl+h = cmd+y", "ctrl+j = cmd+shift+j", "ctrl+u = cmd+alt+u",
         "ctrl+shift+i = cmd+alt+i", "f12 = cmd+alt+i",
         "ctrl+shift+o = cmd+alt+b", "ctrl+shift+delete = cmd+shift+backspace",
         "ctrl+g = cmd+g", "ctrl+f5 = cmd+shift+r",
         "ctrl+f4 = cmd+w", "alt+f4 = cmd+shift+w",
         "ctrl+left = alt+left", "ctrl+right = alt+right",
         "ctrl+shift+left = alt+shift+left", "ctrl+shift+right = alt+shift+right",
         "ctrl+backspace = alt+backspace", "ctrl+delete = alt+delete",
         "ctrl+home = cmd+home", "ctrl+end = cmd+end"]).joined(separator: "\n")

    static func parse(_ text: String) -> [Shortcut: Shortcut]? {
        func chord(_ input: String) -> Shortcut? {
            var parts = input.lowercased().trimmingCharacters(in: .whitespaces).components(separatedBy: "+")
            guard let name = parts.popLast(), let key = keys[name] else { return nil }
            var flags = CGEventFlags()
            for part in parts {
                let flag: CGEventFlags
                switch part {
                case "ctrl": flag = .maskControl
                case "alt": flag = .maskAlternate
                case "shift": flag = .maskShift
                case "win", "cmd": flag = .maskCommand
                default: return nil
                }
                guard !flags.contains(flag) else { return nil }
                flags.insert(flag)
            }
            return Shortcut(key: key, flags: flags.rawValue)
        }
        var rules = [Shortcut: Shortcut]()
        guard text.utf8.count <= 32768 else { return nil }
        for line in text.components(separatedBy: .newlines) where !line.trimmingCharacters(in: .whitespaces).isEmpty {
            let pair = line.components(separatedBy: " = ")
            guard pair.count == 2, let from = chord(pair[0]), let to = chord(pair[1]),
                  rules[from] == nil else { return nil }
            rules[from] = to
        }
        return rules
    }
}

@MainActor private final class KeyboardPresence {
    private let manager = IOHIDManagerCreate(kCFAllocatorDefault, 0)
    init() {
        IOHIDManagerSetDeviceMatching(manager, ["DeviceUsagePage": 1, "DeviceUsage": 6] as CFDictionary)
        IOHIDManagerScheduleWithRunLoop(manager, CFRunLoopGetMain(), CFRunLoopMode.commonModes.rawValue)
    }
    var detected: Bool {
        guard let devices = IOHIDManagerCopyDevices(manager) as? Set<IOHIDDevice> else { return false }
        return devices.contains { device in
            func property(_ key: String) -> Any? { IOHIDDeviceGetProperty(device, key as CFString) }
            guard let transport = property("Transport") as? String,
                  ["USB", "Bluetooth", "Bluetooth Low Energy"].contains(transport),
                  let vendor = property("VendorID") as? Int, vendor > 0, vendor != 1452,
                  property("Built-In") as? Bool != true else { return false }
            let product = (property("Product") as? String ?? "").lowercased()
            return !product.contains("virtual") && !product.contains("karabiner")
        }
    }
}
@preconcurrency import ApplicationServices
import CoreMedia
import CoreVideo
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

    func includes(minimized: Bool, hidden: Bool) -> Bool {
        let tier: WindowTier = !minimized && !hidden ? .foreground : .background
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

private typealias WindowNumberLookup = @convention(c) (AXUIElement, UnsafeMutablePointer<CGWindowID>) -> AXError
private let lookupNumber: WindowNumberLookup? = {
    guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "_AXUIElementGetWindow") else { return nil }
    return unsafeBitCast(symbol, to: WindowNumberLookup.self)
}()

private func axNumber(_ window: AXUIElement) -> CGWindowID? {
    var number: CGWindowID = 0
    guard lookupNumber?(window, &number) == .success, number != 0 else { return nil }
    return number
}

private func focusedElement(_ pid: pid_t) -> AXUIElement? {
    let app = AXUIElementCreateApplication(pid)
    AXUIElementSetMessagingTimeout(app, 0.08)
    guard let ref = attribute(app, kAXFocusedWindowAttribute),
          CFGetTypeID(ref) == AXUIElementGetTypeID() else { return nil }
    return (ref as! AXUIElement)
}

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

private struct FullScreenSpaces {
    var owners = [CGWindowID: pid_t]()
    var current = Set<CGWindowID>()

    init(displays: [[String: Any]]) {
        for display in displays {
            guard let spaces = display["Spaces"] as? [[String: Any]] else { continue }
            let active = (display["Current Space"] as? [String: Any])?["ManagedSpaceID"] as? UInt64
            for space in spaces {
                guard let id = space["fs_wid"] as? CGWindowID, id > 0,
                      let pid = space["pid"] as? pid_t, pid > 0 else { continue }
                owners[id] = pid
                if let active, active == space["ManagedSpaceID"] as? UInt64 { current.insert(id) }
            }
        }
    }

    func activeWindow(for pid: pid_t) -> CGWindowID? {
        let matches = current.filter { owners[$0] == pid }
        return matches.count == 1 ? matches.first : nil
    }

    static func read() -> Self {
        let handle = UnsafeMutableRawPointer(bitPattern: -2)
        guard let connection = dlsym(handle, "SLSMainConnectionID"),
              let copy = dlsym(handle, "SLSCopyManagedDisplaySpaces") else { return Self(displays: []) }
        let cid = unsafeBitCast(connection, to: (@convention(c) () -> Int32).self)()
        let list = unsafeBitCast(copy, to: (@convention(c) (Int32) -> Unmanaged<CFArray>?).self)
        return Self(displays: list(cid)?.takeRetainedValue() as? [[String: Any]] ?? [])
    }
}

private struct SwitchTarget: @unchecked Sendable {
    let pid: pid_t
    let name: String
    let title: String
    let frame: CGRect?
    let screen: ScreenWindow?
    let tier: WindowTier
    var status: String
    let element: AXUIElement?
    let localNumber: Int?

    var heading: String { title.isEmpty ? name : title }
    var displayHeading: String?

    static func distinguish(_ targets: inout [Self]) {
        let groups = Dictionary(grouping: targets.indices) { targets[$0].heading.lowercased() }
        for indices in groups.values where indices.count > 1 {
            let ordered = indices.sorted {
                let a = targets[$0], b = targets[$1]
                return (a.pid, a.screen?.id ?? 0, $0) < (b.pid, b.screen?.id ?? 0, $1)
            }
            for (offset, index) in ordered.enumerated() {
                let item = targets[index]
                let detail = item.heading == item.name ? "" : " · " + item.heading
                targets[index].displayHeading = "\(item.name) #\(offset + 1)\(detail)"
            }
        }
    }

    private static func isFullScreenFrame(_ frame: CGRect, title: String? = nil,
                                          screenSizes: [CGSize], allowToolbarInset: Bool = false) -> Bool {
        guard frame.height >= 400 else { return false }
        return screenSizes.contains { size in
            guard abs(frame.width - size.width) <= 2 else { return false }
            if abs(frame.height - size.height) <= 2 { return true }
            return allowToolbarInset && !(title ?? "").isEmpty && frame.height >= size.height - 180
        }
    }

    static func collect(pid: pid_t, name: String, hidden: Bool,
                        onScreenRecords: [ScreenWindow], allRecords: [ScreenWindow] = [],
                        scope: SwitchScope, screenSizes: [CGSize] = [],
                        numberFor: (AXUIElement) -> CGWindowID? = axNumber,
                        cached: [CGWindowID: AXUIElement] = [:]) -> [Self] {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.15)
        var windows = attribute(app, kAXWindowsAttribute) as? [AXUIElement] ?? []
        for record in allRecords {
            guard let prior = cached[record.id],
                  !windows.contains(where: { CFEqual($0, prior) }),
                  axNumber(prior) == record.id else { continue }
            windows.append(prior)
        }

        let visible = Dictionary(onScreenRecords.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        var remaining = allRecords.filter { visible[$0.id] == nil }.map {
            ScreenWindow(id: $0.id, frame: $0.frame, rank: Int.max, title: $0.title)
        }
        remaining.insert(contentsOf: onScreenRecords, at: 0)
        var result = [Self]()
        var claimed = Set<CGWindowID>()
        let numbered = windows.map { window -> (AXUIElement, CGWindowID?) in
            guard !Task.isCancelled else { return (window, nil) }
            AXUIElementSetMessagingTimeout(window, 0.15)
            return (window, numberFor(window))
        }
        let reserved = Set(numbered.compactMap { $0.1 })
        let known = Dictionary(remaining.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        remaining.removeAll { reserved.contains($0.id) }
        for (window, number) in numbered {
            guard !Task.isCancelled else { return [] }
            let role = attribute(window, kAXSubroleAttribute) as? String
            let full = isFullScreenAXWindow(window)
            guard role == kAXStandardWindowSubrole || role == kAXDialogSubrole || full else { continue }
            if let number, !claimed.insert(number).inserted { continue }
            let minimized = attribute(window, kAXMinimizedAttribute) as? Bool ?? false
            let title = attribute(window, kAXTitleAttribute) as? String ?? ""
            let frame = axFrame(of: window)
            var record: ScreenWindow?
            if let number {
                record = known[number] ?? ScreenWindow(id: number, frame: frame ?? .zero,
                                                       rank: Int.max, title: title)
            } else if let frame {
                record = ScreenWindow.takeExactOrTitled(&remaining, frame: frame, title: title)
                if record == nil && !minimized && !hidden {
                    var strip = remaining.filter { visible[$0.id] != nil && $0.frame.width < 260 }
                    if let match = ScreenWindow.takeByAspect(&strip, frame: frame) {
                        remaining.removeAll { $0.id == match.id }
                        record = match
                    }
                }
            }
            guard scope.includes(minimized: minimized, hidden: hidden) else { continue }
            let status = minimized ? "Minimized" : hidden ? "Hidden" : full ? "Full Screen" : ""
            result.append(Self(pid: pid, name: name, title: title, frame: frame ?? record?.frame,
                               screen: record, tier: minimized || hidden ? .background : .foreground,
                               status: status, element: window, localNumber: nil))
        }

        if scope != .off && !hidden && !screenSizes.isEmpty {
            let claimedPreviewIDs = Set(result.compactMap { $0.screen?.id })
            for record in remaining where !claimedPreviewIDs.contains(record.id) {
                guard Self.isFullScreenFrame(record.frame, title: record.title,
                                             screenSizes: screenSizes, allowToolbarInset: true) else {
                    continue
                }
                let ranked = ScreenWindow(id: record.id, frame: record.frame, rank: Int.max, title: record.title)
                result.append(Self(pid: pid, name: name, title: record.title ?? "",
                                   frame: record.frame, screen: ranked, tier: .foreground,
                                   status: "Full Screen", element: nil, localNumber: nil))
            }
        }
        if scope != .off && !hidden && !screenSizes.isEmpty {
            result += Self.recoverOffSpaceWindows(pid: pid, name: name,
                records: remaining.filter { windows.isEmpty || visible[$0.id] == nil },
                claimedIDs: Set(result.compactMap { $0.screen?.id }), screenSizes: screenSizes)
        }
        return result
    }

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
            let isDisplayFS = Self.isFullScreenFrame(frame, title: title,
                                                     screenSizes: screenSizes, allowToolbarInset: true)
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

    @MainActor private static var elements = [CGWindowID: AXUIElement]()

    @MainActor static func cacheWindows(_ pids: [pid_t]) async {
        let records = ScreenWindow.inventory(onScreenOnly: false)
        let live = Set(records.values.flatMap { $0.map(\.id) })
        elements = elements.filter { live.contains($0.key) }
        await withTaskGroup(of: [CGWindowID: AXUIElement].self) { group in
            for pid in pids {
                guard let frames = records[pid] else { continue }
                group.addTask {
                    let app = AXUIElementCreateApplication(pid)
                    AXUIElementSetMessagingTimeout(app, 0.1)
                    let windows = attribute(app, kAXWindowsAttribute) as? [AXUIElement] ?? []
                    var found = [CGWindowID: AXUIElement]()
                    for window in windows {
                        if let id = axNumber(window), frames.contains(where: { $0.id == id }) {
                            found[id] = window
                        }
                    }
                    return found
                }
            }
            for await found in group where !Task.isCancelled {
                elements.merge(found) { _, new in new }
            }
        }
    }

    @MainActor static func rememberFocus(pid: pid_t, window: AXUIElement?) {
        if let window, let id = axNumber(window) {
            elements[id] = window
            recordActive(pid: pid, windowID: id)
        } else {
            recordActive(pid: pid, windowID: ScreenWindow.inventory()[pid]?.first?.id)
        }
    }
    @MainActor private static var activationSeq = 0
    @MainActor private static var windowRecency = [CGWindowID: Int]()

    @MainActor static func recordActive(pid: pid_t?, windowID: CGWindowID? = nil) {
        guard let pid, pid > 0, let windowID else { return }
        activationSeq += 1
        windowRecency[windowID] = activationSeq
    }

    @MainActor static func recency(of target: SwitchTarget) -> Int {
        target.screen.flatMap { windowRecency[$0.id] } ?? 0
    }

    static func sortTargets(_ targets: inout [Self], frontPid: pid_t?, keyWindowNumber: Int?,
                            frontWindowID: CGWindowID? = nil, recencyLookup: (Self) -> Int) {
        targets.sort { a, b in
            if a.tier != b.tier { return a.tier < b.tier }
            let seqA = recencyLookup(a)
            let seqB = recencyLookup(b)
            if seqA != seqB { return seqA > seqB }
            let r0 = a.tier == .foreground ? (a.screen?.rank ?? Int.max) : Int.max
            let r1 = b.tier == .foreground ? (b.screen?.rank ?? Int.max) : Int.max
            return (r0, a.name, a.title, a.pid, a.screen?.id ?? 0)
                < (r1, b.name, b.title, b.pid, b.screen?.id ?? 0)
        }
        let exact = targets.firstIndex { item in
            guard item.pid == frontPid, item.tier == .foreground else { return false }
            if frontPid == getpid(), let keyWindowNumber { return item.localNumber == keyWindowNumber }
            return frontWindowID != nil && item.screen?.id == frontWindowID
        }
        if let index = exact ?? targets.firstIndex(where: { $0.pid == frontPid && $0.tier == .foreground }),
           index > 0 {
            let current = targets.remove(at: index)
            targets.insert(current, at: 0)
        }
    }

    @MainActor private static var previous = [CGWindowID: Self]()

    @MainActor static func fallback(pid: pid_t, name: String, hidden: Bool, scope: SwitchScope,
                                    visible: [ScreenWindow], records: [ScreenWindow],
                                    screenSizes: [CGSize]) -> [Self] {
        let shown = Dictionary(uniqueKeysWithValues: visible.map { ($0.id, $0) })
        var targets = [Self]()
        for record in records {
            let old = previous[record.id]
            let current = shown[record.id]
            guard current != nil || old?.pid == pid || elements[record.id] != nil else { continue }
            if current == nil && old == nil && scope == .active { continue }
            let minimized = current == nil && old?.status == "Minimized"
            guard scope.includes(minimized: minimized, hidden: hidden) else { continue }
            let full = isFullScreenFrame(record.frame, title: record.title,
                                         screenSizes: screenSizes, allowToolbarInset: true)
            let screen = current ?? ScreenWindow(id: record.id, frame: record.frame,
                                                  rank: Int.max, title: record.title)
            targets.append(Self(pid: pid, name: name, title: record.title ?? old?.title ?? "",
                                frame: screen.frame, screen: screen,
                                tier: minimized || hidden ? .background : .foreground,
                                status: minimized ? "Minimized" : hidden ? "Hidden" : full ? "Full Screen" : "",
                                element: elements[record.id], localNumber: nil))
        }
        return targets
    }

    static func reconcileSpaces(_ spaces: FullScreenSpaces, targets: inout [Self]) {
        // Chromium separates the toolbar and content. The content can be
        // shorter than the display even when it owns a full-screen Space.
        for i in targets.indices {
            guard let id = targets[i].screen?.id, spaces.owners[id] == targets[i].pid,
                  targets[i].tier == .foreground else { continue }
            targets[i].status = "Full Screen"
        }
    }

    @MainActor static func list(_ scope: SwitchScope) async -> [Self] {
        let onScreen = ScreenWindow.inventory(onScreenOnly: true)
        let front = NSWorkspace.shared.frontmostApplication?.processIdentifier
        let allRecords = ScreenWindow.inventory(onScreenOnly: false)
        var result = [Self]()

        for window in NSApp.windows where !(window is NSPanel) && window.level == .normal {
            let number = window.windowNumber
            let screen = onScreen[getpid()]?.first { Int($0.id) == number }
            let isFullScreenWin = window.styleMask.contains(.fullScreen)
            let isActiveWin = !window.isMiniaturized && !NSApp.isHidden
            let tier: WindowTier = isActiveWin ? .foreground : .background
            guard scope.includes(tier: tier) else { continue }
            guard number > 0, window.isVisible || window.isMiniaturized || NSApp.isHidden else { continue }
            let status = window.isMiniaturized ? "Minimized"
                : NSApp.isHidden ? "Hidden"
                : isFullScreenWin ? "Full Screen"
                : ""
            let preview = screen ?? ScreenWindow(id: CGWindowID(number), frame: window.frame,
                                                  rank: Int.max, title: window.title)
            result.append(Self(pid: getpid(), name: "Marke", title: window.title,
                               frame: window.frame, screen: preview, tier: tier, status: status,
                               element: nil, localNumber: number))
        }

        let screenSizes = NSScreen.screens.map(\.frame.size)
        let (replies, continuation) = AsyncStream<(pid_t, [Self])>.makeStream()
        var pending = [pid_t: (name: String, hidden: Bool)]()
        var workers = [Task<Void, Never>]()
        for app in NSWorkspace.shared.runningApplications where app.activationPolicy == .regular {
            let pid = app.processIdentifier, hidden = app.isHidden
            guard pid > 0, pid != getpid(), !hidden || scope == .all else { continue }
            let spaceFrames = onScreen[pid] ?? []
            let widerFrames = allRecords[pid] ?? []
            let name = app.localizedName ?? "Application"
            pending[pid] = (name, hidden)
            let cached = Dictionary(uniqueKeysWithValues: widerFrames.compactMap { frame in
                elements[frame.id].map { (frame.id, $0) }
            })
            workers.append(Task.detached(priority: .userInitiated) {
                guard !Task.isCancelled else { return }
                let items = Self.collect(pid: pid, name: name, hidden: hidden,
                                         onScreenRecords: spaceFrames, allRecords: widerFrames,
                                         scope: scope, screenSizes: screenSizes, cached: cached)
                continuation.yield((pid, items))
            })
        }
        let deadline = Task {
            try? await Task.sleep(for: .milliseconds(50))
            continuation.finish()
        }
        if !pending.isEmpty {
            for await (pid, items) in replies {
                result += items
                pending[pid] = nil
                if pending.isEmpty { break }
            }
        }
        deadline.cancel()
        continuation.finish()
        workers.forEach { $0.cancel() }
        guard !Task.isCancelled else { return [] }
        for (pid, app) in pending {
            result += fallback(pid: pid, name: app.name, hidden: app.hidden, scope: scope,
                               visible: onScreen[pid] ?? [], records: allRecords[pid] ?? [],
                               screenSizes: screenSizes)
        }

        let spaces = FullScreenSpaces.read()
        reconcileSpaces(spaces, targets: &result)
        for (id, pid) in spaces.owners {
            guard !result.contains(where: { $0.screen?.id == id }),
                  let record = allRecords[pid]?.first(where: { $0.id == id }),
                  let app = NSRunningApplication(processIdentifier: pid), pid != getpid(),
                  app.activationPolicy == .regular, !app.isHidden else { continue }
            result.append(Self(pid: pid, name: app.localizedName ?? "Application",
                               title: record.title ?? "", frame: record.frame, screen: record,
                               tier: .foreground, status: "Full Screen", element: elements[id], localNumber: nil))
        }
        var frontWindowID = front.flatMap { onScreen[$0]?.first?.id }
        if let front, NSWorkspace.shared.frontmostApplication?.processIdentifier == front,
           let current = spaces.activeWindow(for: front) {
            frontWindowID = current
            recordActive(pid: front, windowID: current)
        }
        let liveIDs = Set(allRecords.values.flatMap { $0.map(\.id) }).union(result.compactMap { $0.screen?.id })
        windowRecency = windowRecency.filter { liveIDs.contains($0.key) }
        elements = elements.filter { liveIDs.contains($0.key) }
        for item in result {
            if let id = item.screen?.id, let element = item.element { elements[id] = element }
        }
        previous = Dictionary(result.compactMap { item in item.screen.map { ($0.id, item) } },
                              uniquingKeysWith: { first, _ in first })

        Self.sortTargets(&result, frontPid: front,
                         keyWindowNumber: NSApp.keyWindow?.windowNumber,
                         frontWindowID: frontWindowID, recencyLookup: { Self.recency(of: $0) })
        return result
    }

    @MainActor static var pendingFocus: Task<Void, Never>?

    static func resolve(_ windows: [AXUIElement], id: CGWindowID?, title: String, frame: CGRect?) -> AXUIElement? {
        if let id, let exact = windows.first(where: { axNumber($0) == id }) { return exact }
        let matches = windows.filter { window in
            if id != nil && axNumber(window) != nil { return false }
            if !title.isEmpty { return attribute(window, kAXTitleAttribute) as? String == title }
            return frame != nil && axFrame(of: window) == frame
        }
        if matches.count == 1 { return matches[0] }
        guard let frame else { return nil }
        let positioned = matches.filter { axFrame(of: $0) == frame }
        return positioned.count == 1 ? positioned[0] : nil
    }

    static func windowMenuIndex(_ labels: [String], title: String) -> Int? {
        guard let separator = labels.lastIndex(of: "") else { return nil }
        if !title.isEmpty {
            let matches = labels.indices.filter { labels[$0] == title }
            guard matches.count == 1, let index = matches.first, index > separator else { return nil }
            return index
        }
        let trailing = labels.indices.filter { $0 > separator && !labels[$0].isEmpty }
        return trailing.count == 1 ? trailing.first : nil
    }

    private func selectWindowMenu(_ app: AXUIElement, id: CGWindowID) -> Bool {
        func children(_ element: AXUIElement) -> [AXUIElement] {
            attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? []
        }
        let records = ScreenWindow.inventory(onScreenOnly: false)[pid] ?? []
        let record = records.first(where: { $0.id == id })
        guard let record else { return false }
        // A browser's toolbar and menu strip are separate WindowServer
        // records. They are not additional choices in its Window menu.
        let label = record.title.flatMap { $0.isEmpty ? nil : $0 } ?? title
        if label.isEmpty {
            let candidates = records.filter { $0.frame.width >= 200 && $0.frame.height >= 160 }
            guard candidates.count == 1, candidates.first?.id == id else { return false }
        } else if records.contains(where: { $0.id != id && $0.title == label }) {
            return false
        }
        guard let bar = attribute(app, kAXMenuBarAttribute),
              CFGetTypeID(bar) == AXUIElementGetTypeID() else { return false }
        for entry in children(bar as! AXUIElement) {
            guard attribute(entry, kAXTitleAttribute) as? String == "Window",
                  let menu = children(entry).first else { continue }
            let items = children(menu)
            let labels = items.map { attribute($0, kAXTitleAttribute) as? String ?? "" }
            guard let index = Self.windowMenuIndex(labels, title: label),
                  attribute(items[index], kAXRoleAttribute) as? String == kAXMenuItemRole,
                  (attribute(items[index], kAXMenuItemCmdCharAttribute) as? String ?? "").isEmpty,
                  !Task.isCancelled else { return false }
            return AXUIElementPerformAction(items[index], kAXPressAction as CFString) == .success
        }
        return false
    }

    @MainActor func focus() {
        Self.pendingFocus?.cancel()
        if pid == getpid(), let number = localNumber ?? screen.map({ Int($0.id) }),
           let window = NSApp.window(withWindowNumber: number) {
            if NSApp.isHidden { NSApp.unhide(nil) }
            if window.isMiniaturized { window.deminiaturize(nil) }
            let acrossSpaces = !window.isOnActiveSpace || !FullScreenSpaces.read().current.isEmpty
            window.orderFrontRegardless()
            window.makeKey()
            if window.canBecomeMain { window.makeMain() }
            if !NSApp.isActive { NSApp.activate() }
            if acrossSpaces, Bundle.main.bundleURL.pathExtension == "app" {
                let started = ProcessInfo.processInfo.systemUptime
                let previous = NSWorkspace.shared.frontmostApplication?.processIdentifier
                Self.pendingFocus = Task { @MainActor [weak window] in
                    try? await Task.sleep(for: .milliseconds(650))
                    guard !Task.isCancelled, let window, window.windowNumber == number,
                          window.isVisible, !window.isMiniaturized,
                          !window.isOnActiveSpace || !NSApp.isActive || !window.isKeyWindow else { return }
                    let front = NSWorkspace.shared.frontmostApplication?.processIdentifier
                    guard front == previous || front == getpid() else { return }
                    let elapsed = ProcessInfo.processInfo.systemUptime - started
                    guard ![CGEventType.keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown].contains(where: {
                        CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: $0) < elapsed
                    }) else { return }
                    // A local key window can still be on the hidden desktop.
                    // Ask Launch Services to reactivate our existing instance.
                    let config = NSWorkspace.OpenConfiguration()
                    config.createsNewApplicationInstance = false
                    config.activates = true
                    NSWorkspace.shared.openApplication(at: Bundle.main.bundleURL, configuration: config) { _, _ in }
                }
            }
            return
        }
        guard let app = NSRunningApplication(processIdentifier: pid) else { return }
        if app.isHidden { app.unhide() }
        if NSApp.isActive {
            NSApp.yieldActivation(to: app)
            if status != "Full Screen" { _ = app.activate(options: []) }
        }
        let started = ProcessInfo.processInfo.systemUptime
        Self.pendingFocus = Task {
            await applyFocus(app, started: started, isolation: pid == getpid() ? MainActor.shared : nil)
        }
    }

    @MainActor private static func handoff(to app: NSRunningApplication, id: CGWindowID,
                                            started: TimeInterval) async {
        // Launch Services can reactivate our own instance when a background
        // process cannot activate another app. Never reopen the browser by
        // bundle URL: two profiles may be running from the same bundle.
        guard !Task.isCancelled, !app.isTerminated, !NSApp.isActive,
              Bundle.main.bundleURL.pathExtension == "app",
              NSApp.windows.contains(where: { !($0 is NSPanel) && $0.isVisible && !$0.isMiniaturized })
        else { return }
        let config = NSWorkspace.OpenConfiguration()
        config.createsNewApplicationInstance = false
        config.activates = true
        guard let own = try? await NSWorkspace.shared.openApplication(at: Bundle.main.bundleURL, configuration: config),
              own.processIdentifier == getpid() else { return }
        for _ in 0..<12 {
            if NSApp.isActive { break }
            try? await Task.sleep(for: .milliseconds(20))
        }
        let elapsed = ProcessInfo.processInfo.systemUptime - started
        guard !Task.isCancelled, !app.isTerminated, NSApp.isActive,
              FullScreenSpaces.read().owners[id] == app.processIdentifier,
              ![CGEventType.keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown].contains(where: {
                  CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: $0) < elapsed
              }) else { return }
        NSApp.yieldActivation(to: app)
        _ = app.activate(options: [])
    }

    private func applyFocus(_ app: NSRunningApplication, started: TimeInterval,
                            isolation: isolated (any Actor)?) async {
        let axApp = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(axApp, 0.12)
        var target = element
        if let id = screen?.id, status == "Full Screen" || FullScreenSpaces.read().owners[id] == pid {
            // An AX success only acknowledges the request. Wait for the
            // actual Space before retrying, and yield to any newer user input.
            for delay in [0, 750, 900] {
                if delay > 0 { try? await Task.sleep(for: .milliseconds(delay)) }
                guard !Task.isCancelled, !app.isTerminated else { return }
                if delay > 0 {
                    let elapsed = ProcessInfo.processInfo.systemUptime - started
                    if [CGEventType.keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown].contains(where: {
                        CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: $0) < elapsed
                    }) { return }
                }
                let spaces = FullScreenSpaces.read()
                let front = await MainActor.run { NSWorkspace.shared.frontmostApplication?.processIdentifier }
                let shown = ScreenWindow.inventory()[pid]?.contains { $0.id == id } == true
                if front == pid && shown && (spaces.owners[id] == nil || spaces.current.contains(id)) {
                    await Self.recordActive(pid: pid, windowID: id)
                    return
                }
                if delay == 900 { return }
                // AXRaise can make an app active without leaving the old
                // desktop. Request activation by PID before any AX work.
                let accepted = await MainActor.run {
                    !Task.isCancelled && app.activate(options: [])
                }
                guard !Task.isCancelled else { return }
                if accepted, delay == 0, front != pid, spaces.owners[id] == pid,
                   spaces.owners.values.filter({ $0 == pid }).count == 1,
                   !shown {
                    // Give macOS time to complete the initial transition.
                    continue
                }
                if target.flatMap(axNumber) != id || delay > 0 {
                    let windows = attribute(axApp, kAXWindowsAttribute) as? [AXUIElement] ?? []
                    target = windows.first { axNumber($0) == id }
                }
                guard !Task.isCancelled else { return }
                if !accepted || delay > 0 {
                    AXUIElementSetAttributeValue(axApp, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
                }
                if let target {
                    AXUIElementSetMessagingTimeout(target, 0.15)
                    AXUIElementSetAttributeValue(target, kAXMainAttribute as CFString, kCFBooleanTrue)
                    AXUIElementSetAttributeValue(axApp, kAXFocusedWindowAttribute as CFString, target)
                    if AXUIElementPerformAction(target, kAXRaiseAction as CFString) == .success && delay == 0 {
                        continue
                    }
                }
                if delay > 0, spaces.owners[id] == pid, !shown, !accepted {
                    await Self.handoff(to: app, id: id, started: started)
                } else if !Task.isCancelled {
                    _ = selectWindowMenu(axApp, id: id)
                }
            }
            return
        }
        var triedMenu = false
        var focusedSince: TimeInterval?
        for delay in [0, 80, 160, 260, 350, 400, 450, 450] {
            if delay > 0 { try? await Task.sleep(for: .milliseconds(delay)) }
            guard !Task.isCancelled, !app.isTerminated else { return }
            let front = await MainActor.run { NSWorkspace.shared.frontmostApplication?.processIdentifier }
            let now = ProcessInfo.processInfo.systemUptime
            if delay > 0 && [CGEventType.keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown].contains(where: {
                CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: $0) < now - started
            }) { return }
            if let id = screen?.id, delay > 0, front == pid,
               focusedElement(pid).flatMap(axNumber) == id,
               ScreenWindow.inventory()[pid]?.contains(where: { $0.id == id }) == true {
                if let focusedSince, now - focusedSince >= 0.35 {
                    await Self.recordActive(pid: pid, windowID: id)
                    return
                }
                focusedSince = focusedSince ?? now
                continue
            }
            focusedSince = nil
            if let current = target, attribute(current, kAXRoleAttribute) == nil { target = nil }
            if target == nil, let id = screen?.id, let focused = focusedElement(pid), axNumber(focused) == id {
                target = focused
            }
            if target == nil, let windows = attribute(axApp, kAXWindowsAttribute) as? [AXUIElement] {
                target = Self.resolve(windows, id: screen?.id, title: title, frame: frame)
            }
            if !triedMenu, let id = screen?.id,
               status == "Minimized" || target == nil || delay >= 160,
               status == "Minimized" || FullScreenSpaces.read().owners[id] == pid {
                triedMenu = true
                if selectWindowMenu(axApp, id: id), let focused = focusedElement(pid), axNumber(focused) == id {
                    target = focused
                }
            }
            guard !Task.isCancelled else { return }
            if let target {
                AXUIElementSetMessagingTimeout(target, 0.12)
                if status == "Minimized" || attribute(target, kAXMinimizedAttribute) as? Bool == true {
                    AXUIElementSetAttributeValue(target, kAXMinimizedAttribute as CFString, kCFBooleanFalse)
                }
                guard !Task.isCancelled else { return }
                AXUIElementSetAttributeValue(target, kAXMainAttribute as CFString, kCFBooleanTrue)
                AXUIElementSetAttributeValue(axApp, kAXFocusedWindowAttribute as CFString, target)
                AXUIElementPerformAction(target, kAXRaiseAction as CFString)
            }
            if delay == 0 || front != pid {
                guard !Task.isCancelled else { return }
                await MainActor.run {
                    if !Task.isCancelled { _ = app.activate(options: []) }
                }
                guard !Task.isCancelled else { return }
                AXUIElementSetAttributeValue(axApp, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
            }
            if let target, !Task.isCancelled { AXUIElementPerformAction(target, kAXRaiseAction as CFString) }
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
    private lazy var keyboard = KeyboardPresence()
    private let enabledKey = "MarkeUniversalKeyboard"
    private let rulesKey = "MarkeUniversalRules"
    private var rules = [Shortcut: Shortcut]()
    private var pressed = [Int: Shortcut]()
    private var scope: SwitchScope { SwitchScope(rawValue: defaults.integer(forKey: modeKey)) ?? .off }
    var receivingEvents: Bool {
        guard let tap else { return false }
        return CGEvent.tapIsEnabled(tap: tap)
    }
    var suspended = false
    private var installedScope: SwitchScope?
    private var localMonitor: Any?
    private var tap: CFMachPort?
    private var source: CFRunLoopSource?
    private var panel: NSPanel?
    private var previews: Task<Void, Never>?
    private var focusObserver: AXObserver?
    private var observedPID: pid_t?
    private var keyObserver: NSObjectProtocol?
    private var activationObserver: NSObjectProtocol?
    private var spaceObserver: NSObjectProtocol?
    private var windowScan: Task<Void, Never>?
    private var session: UUID?
    private var listing: Task<Void, Never>?
    private var tiles = [Int: SwitchTile]()
    private var loading = false
    private var released = false
    private var showGrid = false
    private var all = [SwitchTarget]()
    private var filtered = [SwitchTarget]()
    private var selection = SwitchSelection()
    private var columns = 1
    private var eaten = Set<Int>()
    private var saveHandler: (@convention(c) (Int32, Bool) -> Void)?

    func registerSaveHandler(_ handler: @escaping @convention(c) (Int32, Bool) -> Void) {
        saveHandler = handler
    }

    func configure(mode: Int, previews: Bool) {
        let clamped = max(0, min(2, mode))
        if scope.rawValue != clamped { defaults.set(clamped, forKey: modeKey) }
        if defaults.object(forKey: previewKey) as? Bool != previews {
            defaults.set(previews, forKey: previewKey)
        }
        // Browser preferences change during navigation. Keep the active chord
        // and its key-up state intact when the listener already matches.
        if !suspended, installedScope == scope, receivingEvents || session != nil { return }
        install()
    }

    // A swallowed session-tap key never reaches AppKit. Handle only events
    // that actually arrive at our own window, before GPUI handles Tab.
    private func localShortcut(_ event: NSEvent) -> NSEvent? {
        guard !suspended, scope != .off, let cg = event.cgEvent else { return event }
        switch event.type {
        case .keyDown:
            guard session != nil || (event.keyCode == 48 && event.modifierFlags.contains(.option))
                else { return event }
            return handle(.keyDown, cg) ? nil : event
        case .keyUp:
            return eaten.remove(Int(event.keyCode)) != nil ? nil : event
        case .flagsChanged:
            if session != nil && !released && !event.modifierFlags.contains(.option) { finish() }
            return event
        default: return event
        }
    }

    private func monitorLocalShortcuts() {
        localMonitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .keyUp, .flagsChanged]) {
            [weak self] event in
            guard let self else { return event }
            return self.localShortcut(event)
        }
    }

    func install() {
        installedScope = nil
        if let localMonitor { NSEvent.removeMonitor(localMonitor) }
        localMonitor = nil
        cancel()
        stopFocusWatcher()
        if let source { CFRunLoopRemoveSource(CFRunLoopGetMain(), source, .commonModes) }
        if let tap { CFMachPortInvalidate(tap) }
        tap = nil
        source = nil
        eaten.removeAll()
        pressed.removeAll()
        rules = defaults.bool(forKey: enabledKey) ? Shortcut.parse(defaults.string(forKey: rulesKey) ?? Shortcut.presets) ?? [:] : [:]
        guard !suspended, scope != .off || !rules.isEmpty, geteuid() != 0 else { return }
        if scope != .off { monitorLocalShortcuts() }
        installedScope = scope
        guard AXIsProcessTrusted() else { return }
        let mask = [CGEventType.keyDown, .keyUp, .flagsChanged].reduce(CGEventMask(0)) {
            $0 | (1 << $1.rawValue)
        }
        tap = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .headInsertEventTap,
            options: .defaultTap, eventsOfInterest: mask, callback: { _, type, event, _ in
                let handled = MainActor.assumeIsolated { WindowSwitcher.shared.handle(type, event) }
                return handled ? nil : Unmanaged.passUnretained(event)
            }, userInfo: nil)
        if let tap {
            source = CFMachPortCreateRunLoopSource(nil, tap, 0)
            CFRunLoopAddSource(CFRunLoopGetMain(), source, .commonModes)
            CGEvent.tapEnable(tap: tap, enable: true)
            if scope != .off { startFocusWatcher() }
        }
    }

    func options() {
        let alert = NSAlert()
        alert.messageText = "Window Switcher"
        alert.informativeText = """
        Hold Option and press Tab to cycle through windows. Shift reverses direction. Type to filter, press 1–9 to jump, or Escape to cancel.

        Active windows include each open window across desktops, Stage Manager and full-screen Spaces, most recently used first. Background adds minimized windows and hidden apps.

        Switching needs Accessibility. Window previews optionally use Screen Recording.
        """
        let menu = NSPopUpButton(frame: .zero)
        menu.addItems(withTitles: ["Off", "Active windows only", "Active + background windows"])
        menu.selectItem(at: scope.rawValue)
        let preview = NSButton(checkboxWithTitle: "Show window previews", target: nil, action: nil)
        preview.state = (defaults.object(forKey: previewKey) as? Bool ?? true) ? .on : .off
        let controls = NSStackView(views: [menu, preview])
        controls.orientation = .vertical
        controls.alignment = .leading
        controls.frame.size = controls.fittingSize
        alert.accessoryView = controls
        alert.addButton(withTitle: "Save")
        alert.addButton(withTitle: "Cancel")
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        let chosenMode = menu.indexOfSelectedItem
        let showPreviews = preview.state == .on
        configure(mode: chosenMode, previews: showPreviews)
        saveHandler?(Int32(chosenMode), showPreviews)
        checkPermissions(showPreviews)
    }

    func keyboardAction(_ action: UInt8) -> UInt8 {
        let connected = keyboard.detected
        if action == 3 {
            DispatchQueue.main.async { self.editKeyboard() }
        } else if action == 1 || (action == 2 && connected) {
            defaults.set(action == 2, forKey: enabledKey)
            install()
            NSLog("Universal Keyboard enabled=%d connected=%d receiving=%d", action == 2, connected, receivingEvents)
            if action == 2 && !suspended && !receivingEvents {
                DispatchQueue.main.async { self.checkPermissions(false) }
            }
        }
        var state: UInt8 = defaults.bool(forKey: enabledKey) ? 1 : 0
        if connected { state |= 2 }
        if receivingEvents && !rules.isEmpty { state |= 4 }
        if suspended { state |= 8 }
        return state
    }

    private func editKeyboard() {
        let alert = NSAlert()
        alert.messageText = "Universal Keyboard"
        let note = NSTextField(wrappingLabelWithString: "Applies to all keyboards while a non-Apple USB or Bluetooth keyboard is connected. Disable overlapping Karabiner rules. Use ctrl, shift, alt, win or cmd and US key names.")
        let scroll = NSScrollView()
        scroll.hasVerticalScroller = true
        scroll.borderType = .bezelBorder
        let editor = NSTextView(frame: NSRect(origin: .zero, size: NSSize(width: 380, height: 180)))
        editor.isRichText = false
        editor.isAutomaticQuoteSubstitutionEnabled = false
        editor.isVerticallyResizable = true
        editor.autoresizingMask = [.width]
        editor.font = .monospacedSystemFont(ofSize: NSFont.systemFontSize, weight: .regular)
        editor.string = defaults.string(forKey: rulesKey) ?? Shortcut.presets
        scroll.documentView = editor
        let stack = NSStackView(views: [note, scroll])
        note.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        scroll.widthAnchor.constraint(equalTo: stack.widthAnchor).isActive = true
        scroll.heightAnchor.constraint(equalToConstant: editor.frame.height).isActive = true
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.frame = NSRect(origin: .zero, size: NSSize(width: 400, height: 360))
        alert.accessoryView = stack
        alert.addButton(withTitle: "Save")
        alert.addButton(withTitle: "Cancel")
        while true {
            guard alert.runModal() == .alertFirstButtonReturn else { return }
            let valid = Shortcut.parse(editor.string)
            if let valid, !valid.isEmpty { break }
            let error = NSAlert()
            error.messageText = "Enter unique shortcuts, one per line, like ctrl+s = cmd+s."
            error.runModal()
        }
        defaults.set(editor.string, forKey: rulesKey)
        if defaults.bool(forKey: enabledKey) {
            install()
            if !suspended { checkPermissions(false) }
        }
    }

    private func checkPermissions(_ showPreviews: Bool) {
        guard scope != .off || !rules.isEmpty else { return }
        if tap == nil {
            let notice = NSAlert()
            notice.messageText = "Keyboard shortcuts are unavailable"
            notice.informativeText = geteuid() == 0 ? "Run Marke as your regular user." :
                "Allow Marke in Privacy & Security → Accessibility. If it’s missing, click + and choose the Marke app selected in Finder. Then reopen Marke or save these settings again."
            if geteuid() != 0 {
                notice.addButton(withTitle: "Open Accessibility")
                notice.addButton(withTitle: "Later")
            }
            if notice.runModal() == .alertFirstButtonReturn, geteuid() != 0,
               let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility") {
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
            pressed.removeAll()
            cancel()
            eaten.removeAll()
            if let tap { CGEvent.tapEnable(tap: tap, enable: true) }
            return false
        }
        let code = Int(event.getIntegerValueField(.keyboardEventKeycode))
        if !rules.isEmpty && (type == .keyDown || type == .keyUp) {
            let source = Shortcut(key: code, flags: event.flags.intersection(Shortcut.modifiers).rawValue)
            if type == .keyDown, event.getIntegerValueField(.keyboardEventAutorepeat) == 0 {
                pressed[code] = nil
                if let to = rules[source], keyboard.detected { pressed[code] = to }
            }
            if let to = pressed[code] {
                if type == .keyUp { pressed[code] = nil }
                event.flags = event.flags.subtracting(Shortcut.modifiers).union(CGEventFlags(rawValue: to.flags))
                event.setIntegerValueField(.keyboardEventKeycode, value: Int64(to.key))
                return false
            }
        }
        guard session != nil || scope != .off else { return false }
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
        SwitchTarget.pendingFocus?.cancel()
        cancel()
        let id = UUID()
        session = id
        loading = true
        let mode = scope
        listing = Task {
            let targets = await SwitchTarget.list(mode)
            guard session == id else { return }
            all = targets
            SwitchTarget.distinguish(&all)
            loading = false
            filter(reset: false)
            if released { finish() }
        }
        Task {
            try? await Task.sleep(for: .milliseconds(55))
            guard session == id && !released else { return }
            showGrid = true
            draw()
        }
    }

    private func move(_ step: Int) {
        if loading { selection.index += step; return }
        let old = selection.index
        selection.move(step, count: filtered.count)
        if step != 0, let before = tiles[old], let after = tiles[selection.index] {
            guard old != selection.index else { return }
            before.selectedTile = false
            after.selectedTile = true
            if visibleFeedOrder.count > 8 { schedulePreviewUpdate() }
            return
        }
        draw()
    }

    private func filter(reset: Bool = true) {
        if reset { selection.index = 0 }
        filtered = all.filter { selection.matches($0.name + " " + ($0.displayHeading ?? $0.title)) }
        if !loading { move(0) }
    }

    private func finish() {
        if loading { released = true; return }
        let target = filtered.indices.contains(selection.index) ? filtered[selection.index] : nil
        cancel()
        DispatchQueue.main.async { [weak self] in
            guard self?.session == nil else { return }
            target?.focus()
        }
    }

    private func cancel() {
        listing?.cancel()
        listing = nil
        previewUpdate?.cancel()
        tiles.removeAll()
        session = nil
        loading = false
        released = false
        showGrid = false
        selection = SwitchSelection()
        filtered.removeAll()
        all.removeAll()
        previews?.cancel()
        previews = nil
        stopLiveFeeds()
        images.removeAll()
        imageViews.removeAll()
        liveLayers.removeAll()
        visibleFeedOrder.removeAll()
        panel?.orderOut(nil)
        panel?.contentView = nil
    }

    private func stopLiveFeeds() {
        for feed in liveFeeds.values { feed.stop() }
        liveFeeds.removeAll()
    }

    @objc private func pick(_ button: NSButton) {
        selection.index = button.tag
        finish()
    }

    private var images = [CGWindowID: NSImage]()
    private var imageViews = [CGWindowID: NSImageView]()
    private var liveLayers = [CGWindowID: CALayer]()
    private var liveFeeds = [CGWindowID: LiveFeed]()
    private var visibleFeedOrder = [CGWindowID]()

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
        liveLayers.removeAll()
        visibleFeedOrder.removeAll()
        tiles.removeAll()
        for (i, rect) in grid.tiles {
            let item = filtered[i]
            let isBackground = item.tier == .background
            let icon = NSRunningApplication(processIdentifier: item.pid)?.icon
            let heading = item.displayHeading ?? item.heading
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
            if let id = item.screen?.id, let image = images[id] {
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
                visibleFeedOrder.append(id)
                let liveLayer = CALayer()
                liveLayer.frame = NSRect(origin: .zero, size: previewRect.size)
                liveLayer.contentsGravity = .resizeAspect
                liveLayer.minificationFilter = .trilinear
                liveLayer.magnificationFilter = .trilinear
                liveLayer.isHidden = true
                view.layer?.addSublayer(liveLayer)
                liveLayers[id] = liveLayer
                if let feed = liveFeeds[id] {
                    feed.attach(to: liveLayer, host: view)
                }
            }
            root.addSubview(view)
            let numberBadge = NSTextField(labelWithString: "\(i + 1)")
            numberBadge.font = .monospacedDigitSystemFont(ofSize: 11, weight: .bold)
            numberBadge.textColor = .white
            numberBadge.alignment = .center
            numberBadge.wantsLayer = true
            numberBadge.layer?.cornerRadius = 6
            numberBadge.layer?.borderWidth = 1
            numberBadge.layer?.masksToBounds = true
            let numWidth = max(20, numberBadge.intrinsicContentSize.width + 10)
            numberBadge.frame = NSRect(x: rect.minX + 14, y: rect.minY + 14, width: numWidth, height: 18)
            numberBadge.setAccessibilityIdentifier("tile-number-\(i + 1)")
            root.addSubview(numberBadge)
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
            tiles[i] = click
            click.numberBadge = numberBadge
            click.selectedTile = i == selection.index
            click.onWindowAction = { [weak self] kind in
                self?.performTileAction(index: i, kind: kind)
            }
            click.toolTip = [item.displayHeading ?? item.name, item.displayHeading == nil ? item.title : "", item.status].filter { !$0.isEmpty }.joined(separator: " · ")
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
            SwitchTarget.distinguish(&all)
            filter(reset: false)
        }
    }

    private func observeFocusedWindow(_ pid: pid_t?) {
        if let focusObserver {
            CFRunLoopRemoveSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(focusObserver), .commonModes)
        }
        focusObserver = nil
        observedPID = pid
        guard let pid, pid != getpid() else { return }
        var observer: AXObserver?
        guard AXObserverCreate(pid, { _, window, _, _ in
            var owner: pid_t = 0
            guard AXUIElementGetPid(window, &owner) == .success else { return }
            MainActor.assumeIsolated {
                guard owner == NSWorkspace.shared.frontmostApplication?.processIdentifier else { return }
                SwitchTarget.rememberFocus(pid: owner, window: window)
            }
        }, &observer) == .success, let observer else { return }
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.1)
        guard AXObserverAddNotification(observer, app, kAXFocusedWindowChangedNotification as CFString, nil) == .success else { return }
        focusObserver = observer
        CFRunLoopAddSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(observer), .commonModes)
    }

    private func stopFocusWatcher() {
        windowScan?.cancel()
        windowScan = nil
        observeFocusedWindow(nil)
        if let keyObserver { NotificationCenter.default.removeObserver(keyObserver) }
        keyObserver = nil
        let center = NSWorkspace.shared.notificationCenter
        if let activationObserver { center.removeObserver(activationObserver) }
        if let spaceObserver { center.removeObserver(spaceObserver) }
        activationObserver = nil
        spaceObserver = nil
    }

    private func trackFrontWindow() {
        guard tap != nil, let pid = NSWorkspace.shared.frontmostApplication?.processIdentifier else { return }
        if observedPID != pid { observeFocusedWindow(pid) }
        if pid == getpid() {
            // The key-window notification already runs on our AppKit thread.
            // Do not synchronously query our own Accessibility server here.
            if let window = NSApp.keyWindow, !(window is NSPanel), window.windowNumber > 0 {
                SwitchTarget.recordActive(pid: pid, windowID: CGWindowID(window.windowNumber))
            }
            return
        }
        if let id = FullScreenSpaces.read().activeWindow(for: pid) {
            SwitchTarget.recordActive(pid: pid, windowID: id)
        } else {
            SwitchTarget.rememberFocus(pid: pid, window: focusedElement(pid))
        }
    }

    private func cacheSpaceWindows(warmList: Bool = false) {
        windowScan?.cancel()
        let pids = NSWorkspace.shared.runningApplications.filter {
            $0.activationPolicy == .regular && $0.processIdentifier != getpid()
        }.map(\.processIdentifier)
        windowScan = Task {
            try? await Task.sleep(for: .milliseconds(200))
            guard !Task.isCancelled else { return }
            await SwitchTarget.cacheWindows(pids)
            if warmList, !Task.isCancelled, session == nil {
                _ = await SwitchTarget.list(scope)
            }
        }
    }

    private func startFocusWatcher() {
        stopFocusWatcher()
        let center = NSWorkspace.shared.notificationCenter
        let update: @Sendable (Notification) -> Void = { [weak self] _ in
            Task { @MainActor in self?.trackFrontWindow() }
        }
        activationObserver = center.addObserver(forName: NSWorkspace.didActivateApplicationNotification,
                                               object: nil, queue: .main, using: update)
        cacheSpaceWindows(warmList: true)
        spaceObserver = center.addObserver(forName: NSWorkspace.activeSpaceDidChangeNotification,
                                          object: nil, queue: .main) { [weak self] _ in
            Task { @MainActor in
                self?.trackFrontWindow()
                self?.cacheSpaceWindows()
            }
        }
        keyObserver = NotificationCenter.default.addObserver(forName: NSWindow.didBecomeKeyNotification,
                                                            object: nil, queue: .main, using: update)
        trackFrontWindow()
    }

    private func makeStreamConfig(for window: SCWindow, targetSize: CGSize, live: Bool = false) -> SCStreamConfiguration {
        let config = SCStreamConfiguration()
        let scale = min(2.0, min(targetSize.width / window.frame.width,
                                 targetSize.height / window.frame.height))
        config.width = max(2, Int(window.frame.width * scale) & ~1)
        config.height = max(2, Int(window.frame.height * scale) & ~1)
        config.scalesToFit = true
        if #available(macOS 14.0, *) { config.captureResolution = .nominal }
        config.showsCursor = false
        config.ignoreShadowsSingleWindow = true
        if live {
            config.pixelFormat = kCVPixelFormatType_32BGRA
            config.minimumFrameInterval = CMTime(value: 1, timescale: 12)
            config.queueDepth = 2
        }
        return config
    }

    private func captureWindow(_ window: SCWindow, targetSize: CGSize) async -> NSImage? {
        guard window.frame.width > 0, window.frame.height > 0 else { return nil }
        let config = makeStreamConfig(for: window, targetSize: targetSize)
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

    private var previewUpdate: Task<Void, Never>?

    private func schedulePreviewUpdate() {
        previewUpdate?.cancel()
        previewUpdate = Task {
            try? await Task.sleep(for: .milliseconds(100))
            guard !Task.isCancelled else { return }
            loadPreviews()
        }
    }

    private func loadPreviews() {
        previewUpdate?.cancel()
        previews?.cancel()
        previews = nil
        let visibleIDs = Set(imageViews.keys)
        for (id, feed) in liveFeeds where !visibleIDs.contains(id) {
            feed.stop()
            liveFeeds.removeValue(forKey: id)
        }
        guard defaults.bool(forKey: previewKey), CGPreflightScreenCaptureAccess(),
              !imageViews.isEmpty else { return }
        var order = visibleFeedOrder
        if filtered.indices.contains(selection.index), let id = filtered[selection.index].screen?.id {
            order.removeAll { $0 == id }
            order.insert(id, at: 0)
        }
        let preferred = Set(order.prefix(1))
        for (id, feed) in liveFeeds where !preferred.contains(id) {
            feed.stop()
            liveFeeds.removeValue(forKey: id)
        }
        previews = Task {
            defer { if !Task.isCancelled { previews = nil } }
            guard let content = try? await SCShareableContent.excludingDesktopWindows(true,
                    onScreenWindowsOnly: false) else { return }
            let windowsByID = Dictionary(
                content.windows.filter { $0.windowLayer == 0 }.map { ($0.windowID, $0) },
                uniquingKeysWith: { first, _ in first }
            )
            guard !Task.isCancelled else { return }
            for id in order.prefix(1) where liveFeeds[id] == nil {
                guard let window = windowsByID[id], window.frame.width > 0, window.frame.height > 0,
                      let view = imageViews[id], let layer = liveLayers[id] else { continue }
                let size = CGSize(width: max(320, view.bounds.width * 2), height: max(200, view.bounds.height * 2))
                let config = makeStreamConfig(for: window, targetSize: size, live: true)
                liveFeeds[id] = LiveFeed(window: window, config: config, layer: layer, host: view)
            }
            while !Task.isCancelled && !imageViews.isEmpty {
                for id in order {
                    guard !Task.isCancelled else { return }
                    guard liveFeeds[id]?.recent != true, let window = windowsByID[id],
                          let view = imageViews[id] else { continue }
                    let size = CGSize(width: max(320, view.bounds.width * 2), height: max(200, view.bounds.height * 2))
                    guard let shot = await captureWindow(window, targetSize: size),
                          !Task.isCancelled, liveFeeds[id]?.recent != true else { continue }
                    images[id] = shot
                    liveLayers[id]?.isHidden = true
                    view.imageScaling = .scaleProportionallyUpOrDown
                    view.image = shot
                }
                try? await Task.sleep(for: .milliseconds(1000))
            }
        }
    }
}

private struct LiveFrameBuffer: @unchecked Sendable {
    let buffer: CVPixelBuffer
}

@MainActor
private final class LiveFeed: NSObject, SCStreamOutput {
    private let stream: SCStream
    private weak var layer: CALayer?
    private weak var hostView: NSImageView?
    private var lastBuffer: CVPixelBuffer?
    private var lastFrame: TimeInterval = 0
    var recent: Bool { !stopped && ProcessInfo.processInfo.systemUptime - lastFrame < 0.75 }
    private var stopped = false
    private static let sampleQueue = DispatchQueue(label: "marke.switcher.livefeed", qos: .userInteractive)

    init?(window: SCWindow, config: SCStreamConfiguration, layer: CALayer, host: NSImageView) {
        self.layer = layer
        self.hostView = host
        let filter = SCContentFilter(desktopIndependentWindow: window)
        self.stream = SCStream(filter: filter, configuration: config, delegate: nil)
        super.init()
        do {
            try stream.addStreamOutput(self, type: .screen, sampleHandlerQueue: Self.sampleQueue)
            let stream = self.stream
            Task { [weak self] in
                do {
                    try await stream.startCapture()
                    if self?.stopped != false { try? await stream.stopCapture() }
                } catch { self?.stop() }
            }
        } catch {
            return nil
        }
    }

    func attach(to layer: CALayer, host: NSImageView) {
        self.layer = layer
        self.hostView = host
        if let lastBuffer {
            showSurface(of: lastBuffer, on: layer, host: host)
        }
    }

    func stop() {
        guard !stopped else { return }
        stopped = true
        layer = nil
        hostView = nil
        lastBuffer = nil
        let stream = self.stream
        Task {
            try? await stream.stopCapture()
        }
    }

    nonisolated func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer,
                            of type: SCStreamOutputType) {
        guard type == .screen, sampleBuffer.isValid,
              let attachments = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
              let statusRaw = attachments.first?[.status] as? Int,
              SCFrameStatus(rawValue: statusRaw) == .complete,
              let pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer) else { return }
        let wrapped = LiveFrameBuffer(buffer: pixelBuffer)
        Task { @MainActor [weak self] in
            self?.present(wrapped)
        }
    }

    private func present(_ frame: LiveFrameBuffer) {
        guard !stopped, let layer, let hostView else { return }
        lastFrame = ProcessInfo.processInfo.systemUptime
        lastBuffer = frame.buffer
        showSurface(of: frame.buffer, on: layer, host: hostView)
    }

    private func showSurface(of buffer: CVPixelBuffer, on layer: CALayer, host: NSImageView) {
        guard let surface = CVPixelBufferGetIOSurface(buffer)?.takeUnretainedValue() else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer.contents = surface
        layer.isHidden = false
        host.image = nil
        CATransaction.commit()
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
    weak var numberBadge: NSTextField?
    var selectedTile = false {
        didSet {
            numberBadge?.layer?.backgroundColor = (selectedTile
                ? NSColor(srgbRed: 0.04, green: 0.48, blue: 1, alpha: 0.92)
                : NSColor.black.withAlphaComponent(0.72)).cgColor
            numberBadge?.layer?.borderColor = NSColor.white.withAlphaComponent(selectedTile ? 0.4 : 0.18).cgColor
            needsDisplay = true
        }
    }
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
        actionBar.frame = NSRect(x: 14, y: isFlipped ? 41 : bounds.height - barH - 41,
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
        blue.withAlphaComponent(selectedTile ? 0.14 : 0.025).setFill()
        outline.fill()
        blue.withAlphaComponent(selectedTile ? 1 : 0.38).setStroke()
        outline.lineWidth = selectedTile ? 3 : 1.5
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

@MainActor @_cdecl("marke_keyboard")
func keyboardAction(_ action: UInt8) -> UInt8 {
    WindowSwitcher.shared.keyboardAction(action)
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
