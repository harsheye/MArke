import AppKit

@main struct WindowSwitcherTests {
    @MainActor static func main() {
        for minimized in [true, false] {
            for hidden in [true, false] {
                let active = !minimized && !hidden
                precondition(SwitchScope.active.includes(minimized: minimized, hidden: hidden) == active)
                precondition(SwitchScope.all.includes(minimized: minimized, hidden: hidden))
                precondition(!SwitchScope.off.includes(minimized: minimized, hidden: hidden))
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
                                    index: n-1, searching: true)
            precondition(layout.tiles.last?.0 == n-1)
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

        // Two completely overlapping windows should both count as on-screen.
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        app.finishLaunching()
        let windows = (0..<2).map { _ in
            NSWindow(contentRect: rect, styleMask: [.titled], backing: .buffered, defer: false)
        }
        for window in windows { window.orderFrontRegardless() }
        RunLoop.main.run(until: Date().addingTimeInterval(0.2))
        let visible = ScreenWindow.inventory()[getpid()] ?? []
        let targets = SwitchTarget.collect(pid: getpid(), name: "Test", hidden: false,
                                           records: visible, scope: .active)
        precondition(targets.count == 2)
        precondition(Set(targets.compactMap { $0.screen?.id }).count == 2)
        // Simulate a Stage Manager group missing from the on-screen inventory.
        let staged = SwitchTarget.collect(pid: getpid(), name: "Test", hidden: false,
                                          records: [], scope: .active)
        precondition(staged.count == 2 && staged.allSatisfy { $0.screen == nil })
        let thumb = CGRect(x: 0, y: 80, width: 120, height: 75)
        var transformed = [ScreenWindow(id: 33, frame: thumb, rank: 3, title: "Browser")]
        precondition(ScreenWindow.take(&transformed, frame: rect, title: "Browser")?.id == 33)
        precondition(SwitchTarget.collect(pid: getpid(), name: "Test", hidden: true,
                                          records: [], scope: .active).isEmpty)
        precondition(SwitchTarget.collect(pid: getpid(), name: "Test", hidden: true,
                                          records: [], scope: .all).count == 2)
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
        print("Keyboard, panel, window scopes, cycling, filtering, duplicate bounds and covered windows passed.")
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
            SwitchTarget(pid: getpid(), name: "Marke", title: $0, screen: nil,
                         status: "", element: nil, localNumber: nil)
        }
        filter()
        precondition(press(48) && selection.index == 1)
        precondition(panel?.isVisible == true && panel?.isKeyWindow == false)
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
