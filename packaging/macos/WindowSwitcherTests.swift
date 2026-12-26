import AppKit

@main struct WindowSwitcherTests {
    @MainActor static func main() {
        for minimized in [true, false] {
            for hidden in [true, false] {
                for onSpace in [true, false] {
                    let fg = !minimized && !hidden && onSpace
                    precondition(SwitchScope.active.includes(minimized: minimized, hidden: hidden, onCurrentSpace: onSpace) == fg)
                    precondition(SwitchScope.all.includes(minimized: minimized, hidden: hidden, onCurrentSpace: onSpace))
                    precondition(!SwitchScope.off.includes(minimized: minimized, hidden: hidden, onCurrentSpace: onSpace))
                }
            }
        }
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
        // they stay foreground when present in onScreenRecords, while off-Space windows stay background.
        let stripThumb = CGRect(x: 15, y: 400, width: 144, height: 90)
        let stripTargets = SwitchTarget.collect(pid: getpid(), name: "Test", hidden: false,
                                                onScreenRecords: [ScreenWindow(id: 33, frame: stripThumb, rank: 3, title: nil)],
                                                scope: .active)
        precondition(stripTargets.count == 1 && stripTargets[0].screen?.id == 33 && stripTargets[0].tier == .foreground)

        // Off-Space windows (empty onScreenRecords) are excluded from active foreground mode,
        // and included as background ("Other Space") in active + background mode.
        precondition(SwitchTarget.collect(pid: getpid(), name: "Test", hidden: false,
                                          onScreenRecords: [], scope: .active).isEmpty)
        let otherSpace = SwitchTarget.collect(pid: getpid(), name: "Test", hidden: false,
                                              onScreenRecords: [], scope: .all)
        precondition(otherSpace.count == 2 && otherSpace.allSatisfy { $0.tier == .background && $0.status == "Other Space" })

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
                ScreenWindow(id: 77, frame: rect, rank: 0, title: ""),
                ScreenWindow(id: 78, frame: rect, rank: 1, title: "")
            ],
            scope: .active, inFullScreenSpace: true
        )
        precondition(fsCrossWindow.count == 2 && fsCrossWindow.allSatisfy { $0.tier == .foreground && $0.status.isEmpty })
        precondition(Set(fsCrossWindow.compactMap { $0.screen?.id }) == [77, 78])

        // Off-Space full-screen records matching a display size (e.g. Brave Full Screen omitted from AX)
        // are recovered into active foreground mode.
        let displaySize = CGSize(width: 3440, height: 1440)
        let recoveredFS = SwitchTarget.collect(
            pid: getpid(), name: "Brave", hidden: false,
            onScreenRecords: [],
            allRecords: [ScreenWindow(id: 99, frame: CGRect(origin: .zero, size: displaySize), rank: 4, title: "Movie")],
            scope: .active, inFullScreenSpace: false, screenSizes: [displaySize]
        )
        precondition(recoveredFS.count == 1 && recoveredFS[0].tier == .foreground && recoveredFS[0].status == "Full Screen" && recoveredFS[0].screen?.id == 99)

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
        print("Keyboard, panel, foreground/background scopes, Stage Manager, cycling, filtering, and covered windows passed.")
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
        let tips = tiles[0].subviews.first!.subviews.compactMap { ($0 as? NSButton)?.toolTip }
        precondition(tips == ["Close Window", "Minimize Window", "Full Screen / Zoom", "Force Quit Marke"])
        precondition(front == NSWorkspace.shared.frontmostApplication?.processIdentifier)
        precondition(press(48, [.maskAlternate, .maskShift]) && selection.index == 0)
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
