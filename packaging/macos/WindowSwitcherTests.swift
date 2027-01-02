import AppKit

@main struct WindowSwitcherTests {
    static func checkMappings() {
        let rules = Shortcut.parse(Shortcut.presets)!
        let source = Shortcut(key: 1, flags: CGEventFlags.maskControl.rawValue)
        precondition(rules[source] == Shortcut(key: 1, flags: CGEventFlags.maskCommand.rawValue))
        precondition(Shortcut.parse("ctrl+a = cmd+a\nctrl+a = cmd+b") == nil)
        precondition(Shortcut.parse("ctrl+bogus = cmd+a") == nil)
        precondition(Shortcut.parse("ctrl+shift+f12 = cmd+left")?.count == 1)
    }
    @MainActor static func main() {
        if CommandLine.arguments.contains("--keyboard-only") {
            checkMappings()
            WindowSwitcher().checkKeyboard()
            return
        }
        for minimized in [true, false] {
            for hidden in [true, false] {
                let fg = !minimized && !hidden
                precondition(SwitchScope.active.includes(minimized: minimized, hidden: hidden) == fg)
                precondition(SwitchScope.all.includes(minimized: minimized, hidden: hidden))
                precondition(!SwitchScope.off.includes(minimized: minimized, hidden: hidden))
            }
        }
        let spaces = FullScreenSpaces(displays: [[
            "Current Space": ["ManagedSpaceID": UInt64(9)],
            "Spaces": [["ManagedSpaceID": UInt64(8), "pid": pid_t(23), "fs_wid": CGWindowID(41)],
                       ["ManagedSpaceID": UInt64(9), "pid": pid_t(23), "fs_wid": CGWindowID(42)]]
        ]])
        precondition(spaces.current == [42] && spaces.owners == [41: 23, 42: 23])
        precondition(spaces.activeWindow(for: 23) == 42 && spaces.activeWindow(for: 24) == nil)
        let inset = CGRect(x: 0, y: 115, width: 3440, height: 1325)
        var chromium = [CGWindowID(42), 54].map { id in
            SwitchTarget(pid: 23, name: "Brave", title: "", frame: inset,
                         screen: ScreenWindow(id: id, frame: inset, rank: 1, title: nil),
                         tier: .foreground, status: "", element: nil, localNumber: nil)
        }
        SwitchTarget.reconcileSpaces(spaces, targets: &chromium)
        precondition(chromium.map(\.status) == ["Full Screen", ""])
        let menu = ["Minimize", "", "Bring All to Front", "", "First", "Second"]
        precondition(SwitchTarget.windowMenuIndex(menu, title: "Second") == 5)
        for label in ["Minimize", "", "Missing", "Bring All to Front"] {
            precondition(SwitchTarget.windowMenuIndex(menu, title: label) == nil)
        }
        precondition(SwitchTarget.windowMenuIndex(menu + ["First"], title: "First") == nil)
        precondition(SwitchTarget.windowMenuIndex(menu + ["Minimize"], title: "Minimize") == nil)
        let wide = CGRect(x: 0, y: 0, width: 1920, height: 900)
        let desktop = CGSize(width: 3440, height: 1440)
        let grid = SwitchGrid(area: desktop, frames: [wide, wide, wide, wide, wide, wide, nil, nil],
                              index: 2, searching: false)
        precondition(grid.columns == 4 && grid.tiles.count == 8)
        precondition(grid.tiles[4].1.minX > grid.tiles[0].1.minX)
        precondition(grid.tiles[6].1.width < grid.tiles[2].1.width)
        for n in 1...65 {
            let area = CGSize(width: 1280, height: 720)
            let layout = SwitchGrid(area: area, frames: Array(repeating: wide, count: n),
                                    index: n - 1, searching: true)
            precondition(layout.tiles.last?.0 == n - 1)
            precondition(layout.size.width <= area.width && layout.size.height <= area.height)
            for (i, frame) in layout.tiles {
                precondition(CGRect(origin: .zero, size: layout.size).contains(frame))
                precondition(!layout.tiles.contains { $0.0 != i && $0.1.intersects(frame) })
            }
        }
        var selection = SwitchSelection()
        selection.move(-1, count: 4)
        precondition(selection.index == 3)
        selection.move(2, count: 4)
        precondition(selection.index == 1)
        selection.move(1, count: 0)
        precondition(selection.index == 0)
        selection.query = "MAR"
        precondition(selection.matches("Marke Documents") && !selection.matches("Notes"))

        let rect = CGRect(x: 10, y: 10, width: 480, height: 300)
        var frames = [ScreenWindow(id: 1, frame: rect, rank: 0, title: "A"),
                      ScreenWindow(id: 2, frame: rect, rank: 1, title: "B")]
        precondition(ScreenWindow.take(&frames, frame: rect, title: "B")?.id == 2)
        precondition(ScreenWindow.take(&frames, frame: rect.offsetBy(dx: 1, dy: 0), title: "")?.id == 1)
        precondition(ScreenWindow.take(&frames, frame: rect, title: "B") == nil)

        // Two completely overlapping windows should both count as foreground on-screen.
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        app.finishLaunching()
        let windows = (0..<2).map { _ in
            NSWindow(contentRect: rect, styleMask: [.titled], backing: .buffered, defer: false)
        }
        for window in windows { window.orderFrontRegardless() }
        RunLoop.main.run(until: Date().addingTimeInterval(0.2))
        let visible = ScreenWindow.inventory(onScreenOnly: true)[getpid()] ?? []
        let targets = SwitchTarget.collect(pid: getpid(), name: "Test", hidden: false,
                                           onScreenRecords: visible, scope: .active)
        precondition(targets.count == 2 && targets.allSatisfy { $0.tier == .foreground })
        precondition(Set(targets.compactMap { $0.screen?.id }).count == 2)

        // Stage Manager strip windows have scaled thumbnail frames and nil titles without Screen Recording;
        // missing screen records must never exclude the second window.
        let stripThumb = CGRect(x: 15, y: 400, width: 144, height: 90)
        let stripTargets = SwitchTarget.collect(pid: getpid(), name: "Test", hidden: false,
                                                onScreenRecords: [ScreenWindow(id: 33, frame: stripThumb, rank: 3, title: nil)],
                                                scope: .active, numberFor: { _ in nil })
        precondition(stripTargets.count == 2 && stripTargets.compactMap { $0.screen?.id } == [33])

        // Off-Space windows are just as active as windows on the current desktop.
        for mode in [SwitchScope.active, .all] {
            let staged = SwitchTarget.collect(pid: getpid(), name: "Test", hidden: false,
                                              onScreenRecords: [], scope: mode)
            precondition(staged.count == 2 && staged.allSatisfy { $0.tier == .foreground })
        }
        // Two identical frames and titles must resolve independently, even in reverse AX order.
        let elements = targets.compactMap { $0.element }
        for item in targets {
            guard let id = item.screen?.id, let element = item.element else { preconditionFailure() }
            let match = SwitchTarget.resolve(elements.reversed(), id: id, title: "", frame: rect)
            precondition(match.map { CFEqual($0, element) } == true)
        }
        precondition(SwitchTarget.resolve(elements, id: 0, title: "", frame: rect) == nil)
        var recent = targets
        for item in targets + targets.reversed() {
            SwitchTarget.recordActive(pid: item.pid, windowID: item.screen?.id)
            SwitchTarget.sortTargets(&recent, frontPid: nil, keyWindowNumber: nil, recencyLookup: SwitchTarget.recency)
            precondition(recent.first?.screen?.id == item.screen?.id)
        }

        // Hidden apps are excluded in active mode and marked Hidden in active + background mode.
        precondition(SwitchTarget.collect(pid: getpid(), name: "Test", hidden: true,
                                          onScreenRecords: [], scope: .active).isEmpty)
        let hiddenTargets = SwitchTarget.collect(pid: getpid(), name: "Test", hidden: true,
                                                 onScreenRecords: [], scope: .all)
        precondition(hiddenTargets.count == 2 && hiddenTargets.allSatisfy { $0.tier == .background && $0.status == "Hidden" })

        // When triggered inside a Full Screen app's Space, off-Space non-minimized Desktop windows
        // are still surfaced in active foreground mode so you can switch out anywhere across Spaces.
        let fsCrossWindow = SwitchTarget.collect(
            pid: getpid(), name: "Test", hidden: false,
            onScreenRecords: [],
            allRecords: [
                ScreenWindow(id: 77, frame: axFrame(of: elements[0])!, rank: 0, title: ""),
                ScreenWindow(id: 78, frame: axFrame(of: elements[1])!, rank: 1, title: "")
            ],
            scope: .active, numberFor: { _ in nil }
        )
        precondition(fsCrossWindow.count == 2 && fsCrossWindow.allSatisfy { $0.tier == .foreground && $0.status.isEmpty })
        precondition(Set(fsCrossWindow.compactMap { $0.screen?.id }) == [77, 78])

        // Off-Space full-screen records matching a display size or inset below browser/menu chrome
        // (e.g. Brave Full Screen omitted from AX) are recovered into active foreground mode.
        let displaySize = CGSize(width: 3440, height: 1440)
        let recoveredFS = SwitchTarget.collect(
            pid: 999999, name: "Brave", hidden: false,
            onScreenRecords: [],
            allRecords: [
                ScreenWindow(id: 98, frame: CGRect(x: 0, y: 0, width: 3440, height: 117), rank: 3, title: ""),
                ScreenWindow(id: 99, frame: CGRect(x: 0, y: 81, width: 3440, height: 1359), rank: 4, title: "Inbox - Brave")
            ],
            scope: .active, screenSizes: [displaySize]
        )
        precondition(recoveredFS.count == 1 && recoveredFS[0].tier == .foreground && recoveredFS[0].status == "Full Screen" && recoveredFS[0].screen?.id == 99)

        // A single application can have multiple full-screen windows in separate Spaces.
        let fullRecords = [CGWindowID(120), 121].map {
            ScreenWindow(id: $0, frame: CGRect(origin: .zero, size: displaySize), rank: 1, title: "Same")
        }
        let twoFull = SwitchTarget.collect(pid: 999999, name: "Test", hidden: false,
                                          onScreenRecords: [], allRecords: fullRecords,
                                          scope: .active, screenSizes: [displaySize])
        precondition(Set(twoFull.compactMap { $0.screen?.id }) == [120,121])

        var duplicates = twoFull + [SwitchTarget(pid: 888888, name: "Test", title: "Same",
            frame: rect, screen: nil, tier: .foreground, status: "", element: nil, localNumber: nil)]
        SwitchTarget.distinguish(&duplicates)
        precondition(Set(duplicates.compactMap(\.displayHeading)).count == 3)
        let originalLabels = duplicates.map(\.displayHeading)
        duplicates.reverse()
        SwitchTarget.distinguish(&duplicates)
        precondition(duplicates.map(\.displayHeading) == Array(originalLabels.reversed()))
        SwitchTarget.sortTargets(&duplicates, frontPid: 999999, keyWindowNumber: nil,
                                 frontWindowID: 121) { $0.screen?.id == 120 ? 10 : 0 }
        precondition(duplicates.first?.screen?.id == 121)

        let offSpaceRecovered = SwitchTarget.recoverOffSpaceWindows(
            pid: 999,
            name: "Docker Desktop",
            records: [
                ScreenWindow(id: 111, frame: CGRect(x: 0, y: 0, width: 3440, height: 30), rank: 1, title: ""),
                ScreenWindow(id: 112, frame: CGRect(x: 0, y: 940, width: 500, height: 500), rank: 2, title: ""),
                ScreenWindow(id: 113, frame: CGRect(x: 2760, y: 335, width: 320, height: 140), rank: 3, title: "Restore pages?"),
                ScreenWindow(id: 114, frame: CGRect(x: 1085, y: 209, width: 1270, height: 720), rank: 4, title: "Containers - Docker Desktop")
            ],
            claimedIDs: [],
            screenSizes: [displaySize]
        )
        precondition(offSpaceRecovered.count == 1 && offSpaceRecovered[0].screen?.id == 114 && offSpaceRecovered[0].status.isEmpty)

        // Most-recently-active sorting orders foreground targets strictly by MRU sequence,
        // falling back to window rank when unvisited, while keeping background windows after foreground.
        var sorted = [
            SwitchTarget(pid: 10, name: "Older", title: "A", frame: nil,
                         screen: ScreenWindow(id: 10, frame: rect, rank: 1, title: "A"),
                         tier: .foreground, status: "", element: nil, localNumber: nil),
            SwitchTarget(pid: 20, name: "Bg", title: "B", frame: nil,
                         screen: ScreenWindow(id: 20, frame: rect, rank: 0, title: "B"),
                         tier: .background, status: "Minimized", element: nil, localNumber: nil),
            SwitchTarget(pid: 30, name: "RecentFS", title: "C", frame: nil,
                         screen: ScreenWindow(id: 30, frame: rect, rank: Int.max, title: "C"),
                         tier: .foreground, status: "Full Screen", element: nil, localNumber: nil),
            SwitchTarget(pid: 40, name: "Front", title: "D", frame: nil,
                         screen: ScreenWindow(id: 40, frame: rect, rank: 0, title: "D"),
                         tier: .foreground, status: "", element: nil, localNumber: nil),
        ]
        SwitchTarget.sortTargets(&sorted, frontPid: 40, keyWindowNumber: nil) { target in
            target.pid == 30 ? 9 : (target.pid == 40 ? 10 : 0)
        }
        precondition(sorted.map(\.pid) == [40, 30, 10, 20])

        // Slow apps can still supply visible targets through WindowServer.
        let record = ScreenWindow(id: 777, frame: rect, rank: 2, title: "Visible")
        let missing = ScreenWindow(id: 778, frame: rect, rank: 3, title: "Unknown")
        let fallback = SwitchTarget.fallback(pid: 42, name: "Slow", hidden: false, scope: .active,
                                             visible: [record], records: [record, missing], screenSizes: [desktop])
        precondition(fallback.count == 1 && fallback.first?.screen?.id == 777)
        precondition(SwitchTarget.fallback(pid: 42, name: "Slow", hidden: true, scope: .active,
                                           visible: [record], records: [record], screenSizes: [desktop]).isEmpty)

        for window in windows { window.title = "Identical title" }
        for target in targets.reversed() {
            target.focus()
            RunLoop.main.run(until: Date().addingTimeInterval(0.1))
            let front = ScreenWindow.inventory()[getpid()]?.first
            precondition(front?.id == target.screen?.id)
        }
        WindowSwitcher.shared.checkLocalShortcut(windows[0], sibling: windows[1])
        for window in windows {
            precondition(visible.contains { Int($0.id) == window.windowNumber })
            window.orderOut(nil)
        }
        // Open the real configuration alert and close without changing permissions.
        let check = Timer(timeInterval: 0.3, repeats: false) { _ in
            MainActor.assumeIsolated {
                func descendants(_ view: NSView) -> [NSView] {
                    [view] + view.subviews.flatMap { descendants($0) }
                }
                let views = descendants(NSApp.modalWindow!.contentView!)
                let menu = views.compactMap { $0 as? NSPopUpButton }.first!
                precondition(menu.itemTitles == ["Off", "Active windows only", "Active + background windows"])
                precondition(menu.visibleRect.width > 100 && menu.visibleRect.height > 10)
                precondition(views.contains { ($0 as? NSButton)?.title == "Show window previews" })
                NSApp.stopModal(withCode: .alertSecondButtonReturn)
            }
        }
        RunLoop.main.add(check, forMode: .modalPanel)
        checkMappings()
        WindowSwitcher.shared.options()
        WindowSwitcher.shared.checkPanel()
        print("Independent window IDs, MRU, full-screen siblings, Stage Manager, keyboard, panel, filtering and scopes passed.")
    }
}

extension WindowSwitcher {
    func checkKeyboard() {
        let event = CGEvent(keyboardEventSource: nil, virtualKey: 1, keyDown: true)!
        event.flags = [.maskControl, .maskShift]
        precondition(keyboardAction(0) & 1 == 0)
        precondition(!handle(.keyDown, event) && event.flags == [.maskControl, .maskShift])
        precondition(keyboard.detected, "Connect a physical non-Apple keyboard for this check")
        rules = Shortcut.parse(Shortcut.presets)!
        for type in [CGEventType.keyDown, .keyUp] {
            event.flags = [.maskControl, .maskShift]
            precondition(!handle(type, event))
            precondition(event.flags == [.maskCommand, .maskShift])
            precondition(event.getIntegerValueField(.keyboardEventKeycode) == 1)
        }
        precondition(pressed.isEmpty)
        print("Physical keyboard detected. Disabled pass-through and synthetic Ctrl+Shift+S down/up to Cmd+Shift+S passed.")
    }
    fileprivate func checkLocalShortcut(_ window: NSWindow, sibling: NSWindow) {
        let old = defaults.object(forKey: modeKey)
        defer { defaults.set(old, forKey: modeKey); cancel(); eaten.removeAll() }
        defaults.set(SwitchScope.active.rawValue, forKey: modeKey)
        func key(_ type: NSEvent.EventType, _ code: UInt16, _ flags: NSEvent.ModifierFlags) -> NSEvent {
            NSEvent.keyEvent(with: type, location: .zero, modifierFlags: flags,
                timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                context: nil, characters: type == .flagsChanged ? "" : "\t",
                charactersIgnoringModifiers: "\t", isARepeat: false, keyCode: code)!
        }
        precondition(localShortcut(key(.keyDown, 48, [])) != nil && session == nil)
        precondition(localShortcut(key(.keyDown, 48, .command)) != nil && session == nil)
        precondition(localShortcut(key(.keyDown, 48, .option)) == nil && selection.index == 1)
        precondition(localShortcut(key(.keyUp, 48, .option)) == nil)
        precondition(localShortcut(key(.keyDown, 48, [.option, .shift])) == nil && selection.index == 0)
        precondition(localShortcut(key(.flagsChanged, 58, [])) != nil && released)
        cancel()
        eaten.removeAll()
        installedScope = scope
        monitorLocalShortcuts()
        defer {
            if let localMonitor { NSEvent.removeMonitor(localMonitor) }
            localMonitor = nil
            installedScope = nil
        }
        NSApp.sendEvent(key(.keyDown, 48, .option))
        let started = session
        precondition(started != nil && selection.index == 1)
        configure(mode: scope.rawValue, previews: defaults.bool(forKey: previewKey))
        precondition(session == started && selection.index == 1)
        NSApp.sendEvent(key(.keyUp, 48, .option))
        precondition(eaten.isEmpty)
        let deadline = Date().addingTimeInterval(2)
        while panel?.isVisible != true && Date() < deadline {
            RunLoop.main.run(until: Date().addingTimeInterval(0.02))
            NSApp.updateWindows()
        }
        precondition(panel?.isVisible == true && filtered.contains { $0.localNumber == window.windowNumber })
        NSApp.sendEvent(key(.keyDown, 53, .option))
        precondition(session == nil && panel?.isVisible == false)

        // Exercise a quick release with a real, overlapping sibling window.
        let local = [window, sibling].map { w in
            SwitchTarget(pid: getpid(), name: "Marke", title: w.title, frame: w.frame,
                         screen: nil, tier: .foreground, status: "", element: nil, localNumber: w.windowNumber)
        }
        window.orderFrontRegardless()
        session = UUID()
        all = local
        filter()
        NSApp.sendEvent(key(.keyDown, 48, .option))
        NSApp.sendEvent(key(.keyUp, 48, .option))
        precondition(selection.index == 1 && filtered[1].localNumber == sibling.windowNumber)
        NSApp.sendEvent(key(.flagsChanged, 58, []))
        let focusDeadline = Date().addingTimeInterval(1.5)
        let ids = Set([window, sibling].map { CGWindowID($0.windowNumber) })
        func frontSibling() -> CGWindowID? {
            ScreenWindow.inventory()[getpid()]?.first { ids.contains($0.id) }?.id
        }
        while frontSibling() != CGWindowID(sibling.windowNumber) && Date() < focusDeadline {
            RunLoop.main.run(until: Date().addingTimeInterval(0.02))
            NSApp.updateWindows()
        }
        precondition(session == nil && frontSibling() == CGWindowID(sibling.windowNumber))
    }

    fileprivate func checkPanel() {
        let front = NSWorkspace.shared.frontmostApplication?.processIdentifier
        func press(_ code: CGKeyCode, _ flags: CGEventFlags = .maskAlternate) -> Bool {
            let event = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: true)!
            event.flags = flags
            return handle(.keyDown, event)
        }
        precondition(!press(48, .maskCommand))
        session = UUID()
        showGrid = true
        all = ["First", "Second"].map {
            SwitchTarget(pid: getpid(), name: "Marke", title: $0, frame: nil, screen: nil,
                         tier: .foreground, status: "", element: nil, localNumber: nil)
        }
        filter()
        precondition(press(48) && selection.index == 1)
        precondition(panel?.isVisible == true && panel?.isKeyWindow == false)
        let tiles = panel!.contentView!.subviews.compactMap { $0 as? SwitchTile }
        precondition(tiles.count == 2)
        let numbers = panel!.contentView!.subviews
            .compactMap { $0 as? NSTextField }
            .filter { $0.accessibilityIdentifier().hasPrefix("tile-number-") }
            .map(\.stringValue)
        precondition(numbers == ["1", "2"])
        let bar = tiles[0].subviews.first!
        let top = tiles[0].isFlipped ? bar.frame.minY : tiles[0].bounds.height - bar.frame.maxY
        precondition(bar.frame.minX == 14 && top == 41)
        let tips = tiles[0].subviews.first!.subviews.compactMap { ($0 as? NSButton)?.toolTip }
        precondition(tips == ["Close Window", "Minimize Window", "Full Screen / Zoom", "Force Quit Marke"])
        precondition(front == NSWorkspace.shared.frontmostApplication?.processIdentifier)
        precondition(press(48, [.maskAlternate, .maskShift]) && selection.index == 0)
        precondition(tiles[0].selectedTile && !tiles[1].selectedTile)
        let root = panel!.contentView!
        for _ in 0..<100 { precondition(press(48)) }
        precondition(panel!.contentView === root && tiles[0].superview === root)
        precondition(tiles[0].selectedTile && !tiles[1].selectedTile)
        precondition(press(53) && panel?.isVisible == false && session == nil)
        session = UUID()
        loading = true
        precondition(press(48))
        let release = CGEvent(keyboardEventSource: nil, virtualKey: 58, keyDown: false)!
        release.flags = []
        precondition(!handle(.flagsChanged, release) && released)
        cancel()
    }
}
