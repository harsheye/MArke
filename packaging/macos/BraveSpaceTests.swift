extension WindowSwitcher {
  @MainActor func chord(_ wanted: CGWindowID) async -> Bool {
    defaults.set(2, forKey: modeKey)
    defaults.set(false, forKey: previewKey)
    func press() {
      let e = CGEvent(keyboardEventSource: nil, virtualKey: 48, keyDown: true)!
      e.flags = .maskAlternate
      precondition(handle(.keyDown, e))
      precondition(handle(.keyUp, e))
    }
    press()
    for _ in 0..<60 {
      if !loading && panel?.isVisible == true { break }
      try? await Task.sleep(for: .milliseconds(20))
    }
    print("panel", panel?.isVisible == true, "count", filtered.count)
    guard let i = filtered.firstIndex(where: { $0.screen?.id == wanted }) else {
      cancel()
      print("missing", wanted)
      return false
    }
    for _ in filtered.indices {
      if selection.index == i { break }
      press()
    }
    print(
      "picked", filtered[selection.index].pid, filtered[selection.index].screen?.id ?? 0,
      filtered[selection.index].status)
    let up = CGEvent(keyboardEventSource: nil, virtualKey: 58, keyDown: false)!
    up.flags = []
    _ = handle(.flagsChanged, up)
    return true
  }
}
@main struct Check {
  @MainActor static func main() {
    let app = NSApplication.shared
    app.setActivationPolicy(.regular)
    app.finishLaunching()
    let w = NSWindow(
      contentRect: CGRect(x: 300, y: 300, width: 720, height: 460),
      styleMask: [.titled, .closable], backing: .buffered, defer: false)
    w.title = "Marke full-screen test"
    w.isReleasedWhenClosed = false
    w.makeKeyAndOrderFront(nil)
    app.activate(ignoringOtherApps: true)
    var done = false
    var passed = false
    Task { @MainActor in
      defer { done = true }
      try? await Task.sleep(for: .milliseconds(900))
      guard
        let (id, pid) = FullScreenSpaces.read().owners.first(where: {
          NSRunningApplication(processIdentifier: $0.value)?.localizedName == "Brave Browser"
        })
      else {
        print("No Brave space")
        return
      }
      if CommandLine.arguments.contains("--background") {
        guard
          let finder = NSRunningApplication.runningApplications(
            withBundleIdentifier: "com.apple.finder"
          ).first
        else { return }
        app.yieldActivation(to: finder)
        _ = finder.activate(options: [])
        try? await Task.sleep(for: .milliseconds(600))
      }
      guard !app.isActive, w.isOnActiveSpace, !FullScreenSpaces.read().current.contains(id) else {
        print("Start on a regular desktop with Finder available")
        return
      }
      guard await WindowSwitcher.shared.chord(id) else { return }
      try? await Task.sleep(for: .milliseconds(1900))
      let ok =
        NSWorkspace.shared.frontmostApplication?.processIdentifier == pid
        && FullScreenSpaces.read().current.contains(id)
        && ScreenWindow.inventory()[pid]?.contains { $0.id == id } == true
      print("Brave", ok)
      guard ok, await WindowSwitcher.shared.chord(CGWindowID(w.windowNumber)) else { return }
      try? await Task.sleep(for: .milliseconds(1800))
      passed =
        app.isActive && w.isOnActiveSpace && w.isKeyWindow
        && !FullScreenSpaces.read().current.contains(id)
      print("Round trip passed", passed)
    }
    let end = Date().addingTimeInterval(10)
    while !done && Date() < end {
      if let e = app.nextEvent(
        matching: .any, until: Date().addingTimeInterval(0.02), inMode: .default, dequeue: true)
      {
        app.sendEvent(e)
      }
      app.updateWindows()
    }
    w.close()
    exit(passed ? 0 : 1)
  }
}
