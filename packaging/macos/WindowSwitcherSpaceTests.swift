// Opt-in integration test. Creates two temporary full-screen Spaces.
extension SwitchTarget {
  @MainActor static func testWindows() -> [Self] {
    let pid = getpid()
    return collect(
      pid: pid, name: "Test", hidden: false,
      onScreenRecords: ScreenWindow.inventory()[pid] ?? [],
      allRecords: ScreenWindow.inventory(onScreenOnly: false)[pid] ?? [],
      scope: .active, screenSizes: NSScreen.screens.map(\.frame.size), cached: elements)
  }
}
@main struct SpaceTest {
  @MainActor static func main() {
    let app = NSApplication.shared
    app.setActivationPolicy(.regular)
    app.finishLaunching()
    NSWindow.allowsAutomaticWindowTabbing = false
    let windows = (0..<3).map { i in
      let w = NSWindow(
        contentRect: CGRect(x: 260, y: 220, width: 820, height: 560),
        styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
      w.title = "Marke verification \(i)"
      w.isReleasedWhenClosed = false
      w.collectionBehavior = [.fullScreenPrimary]
      return w
    }
    @MainActor func wait(_ seconds: TimeInterval) {
      let end = Date().addingTimeInterval(seconds)
      while Date() < end {
        if let event = app.nextEvent(
          matching: .any, until: Date().addingTimeInterval(0.01), inMode: .default, dequeue: true)
        {
          app.sendEvent(event)
        }
        app.updateWindows()
      }
    }
    app.activate(ignoringOtherApps: true)
    for w in windows.reversed() { w.makeKeyAndOrderFront(nil) }
    wait(0.45)
    var ready = false
    Task { @MainActor in
      await SwitchTarget.cacheWindows([getpid()])
      ready = true
    }
    wait(0.5)
    precondition(ready)
    for w in windows.prefix(2) {
      w.makeKeyAndOrderFront(nil)
      wait(1.6)
      w.toggleFullScreen(nil)
      wait(3.2)
      print(
        "fullscreens", windows.map { $0.styleMask.contains(.fullScreen) }, "fullscreen",
        w.windowNumber, w.styleMask.contains(.fullScreen), w.isOnActiveSpace)
    }
    var ok = windows.prefix(2).allSatisfy { $0.styleMask.contains(.fullScreen) }
    for i in [0, 1, 2, 0] {
      let w = windows[i]
      let id = CGWindowID(w.windowNumber)
      let targets = SwitchTarget.testWindows()
      guard let item = targets.first(where: { $0.screen?.id == id }) else {
        print("Missing window", id)
        ok = false
        continue
      }
      item.focus()
      wait(2.2)
      let reached =
        w.isOnActiveSpace && w.isKeyWindow
        && windows.prefix(2).allSatisfy { $0.styleMask.contains(.fullScreen) }
      print(
        "front", NSWorkspace.shared.frontmostApplication?.localizedName ?? "?", "active",
        app.isActive, "focus", i, "expected", w.windowNumber, "key",
        app.keyWindow?.windowNumber ?? -1, "active Space", w.isOnActiveSpace, "passed", reached)
      ok = ok && reached
    }
    for w in windows { w.close() }
    wait(0.4)
    exit(ok ? 0 : 1)
  }
}
