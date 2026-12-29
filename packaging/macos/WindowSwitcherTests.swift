import AppKit

@main struct WindowSwitcherTests {
    @MainActor static func main() {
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

        // When AX returns nothing for an off-Space Desktop app while inside Full Screen,
        // recoverOffSpaceWindows keeps real titled/large windows and skips 500x500/menu-bar/tiny placeholders.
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
        WindowSwitcher.shared.options()
        WindowSwitcher.shared.checkPanel()
        print("Independent window IDs, MRU, full-screen siblings, Stage Manager, keyboard, panel, filtering and scopes passed.")
    }
}

extension WindowSwitcher {
    // Feed events directly into the handler, without a global tap or permissions.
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
