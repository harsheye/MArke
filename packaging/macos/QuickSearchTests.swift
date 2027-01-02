import AppKit
import Carbon.HIToolbox

struct MarkeItem {
    var path: String
    var folder: Bool
}
actor Results {
    static let shared = Results()
    func search(_ query: String, scope: UInt8) throws -> [MarkeItem] {
        if query == "screenshots from last 5 days" {
            return [MarkeItem(path: "/Users/Shared/Screenshot new.png", folder: false)]
        }
        return [MarkeItem(path: "/Applications/Marke.app", folder: true),
         MarkeItem(path: "/Users/Shared/Reports", folder: true)] +
            (1...14).map { MarkeItem(path: "/Users/Shared/Report-\($0).txt", folder: false) }
    }
}
func deliver(_ text: String, _ item: SearchAction) { fatalError("Unexpected open") }

@main struct QuickSearchTests {
    @MainActor static func main() {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        app.finishLaunching()
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        let front = NSWorkspace.shared.frontmostApplication?.processIdentifier
        let search = QuickSearch.shared
        UserDefaults.standard.register(defaults: ["MarkeQuickPinnedPaths": ["/System/Applications/Mail.app"]])
        search.install()
        let key = "⌃⌥⇧J"
        search.configure(true, key, 7)
        precondition(search.registered, "Test shortcut unavailable")
        guard !app.isActive && !app.windows.contains(where: { $0.isVisible }) else { exit(2) }
        var event: EventRef?
        precondition(CreateEvent(nil, OSType(kEventClassKeyboard), UInt32(kEventHotKeyPressed),
            GetCurrentEventTime(), 0, &event) == noErr)
        var id = EventHotKeyID(signature: 0x4D524B45, id: 1)
        precondition(SetEventParameter(event, EventParamName(kEventParamDirectObject),
            EventParamType(typeEventHotKeyID), MemoryLayout<EventHotKeyID>.size, &id) == noErr)
        precondition(SendEventToEventTarget(event, GetApplicationEventTarget()) == noErr)
        ReleaseEvent(event)
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        guard let panel = app.windows.first(where: { $0.title == "Marke Quick Search" }) else {
            fatalError("Panel missing")
        }
        NSLog("Visible %d key %d front app unchanged %d", panel.isVisible, panel.isKeyWindow, front == NSWorkspace.shared.frontmostApplication?.processIdentifier)
        guard front != nil, front == NSWorkspace.shared.frontmostApplication?.processIdentifier, panel.isVisible, panel.isKeyWindow else { exit(1) }
        precondition(panel.level > .normal && panel.collectionBehavior.contains(.canJoinAllSpaces))
        precondition(panel.collectionBehavior.contains(.fullScreenAuxiliary))
        let surface = panel.contentView!
        let field = surface.subviews.compactMap { $0 as? NSTextField }.first { $0.isEditable }!
        let card = surface.subviews.first { $0.subviews.contains { $0 is QuickCategories } }!
        precondition(card.isHidden)
        func waitUntil(_ timeout: TimeInterval, _ ready: () -> Bool) {
            let deadline = Date().addingTimeInterval(timeout)
            while !ready() && Date() < deadline {
                RunLoop.main.run(until: Date().addingTimeInterval(0.05))
            }
        }
        waitUntil(6) { !card.isHidden }
        precondition(!card.isHidden && card.frame.height < 80)
        precondition(card.subviews.contains { ($0 as? NSTextField)?.stringValue == "Pinned" })
        print("PASS initial search bar and delayed pinned strip")
        field.stringValue = "screenshots from last 5 days"
        search.controlTextDidChange(Notification(name: NSControl.textDidChangeNotification))
        let results = card.subviews.compactMap { $0 as? NSScrollView }.first!.documentView!
        waitUntil(2) { results.subviews.first?.accessibilityLabel() == "Screenshot new.png" }
        precondition(results.subviews.count == 1 && results.subviews[0].accessibilityLabel() == "Screenshot new.png")
        precondition(QuickHit.installed(matching: "Mail from last 5 days").isEmpty)
        print("PASS natural query forwarding and app fallback filtering")
        field.stringValue = "quick-search-fixture"
        search.controlTextDidChange(Notification(name: NSControl.textDidChangeNotification))
        waitUntil(2) { results.subviews.count == 16 }
        let scroll = card.subviews.compactMap { $0 as? NSScrollView }.first!
        let rows = scroll.documentView!
        precondition(rows.subviews.count == 16 && rows.frame.height > scroll.documentVisibleRect.height)
        let click = NSEvent.mouseEvent(with: .rightMouseDown, location: .zero, modifierFlags: [],
            timestamp: 0, windowNumber: panel.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
        let fileMenu = rows.subviews[2].menu(for: click)!
        precondition(fileMenu.items.contains { $0.title.hasPrefix("Open With") && $0.hasSubmenu })
        precondition(fileMenu.item(withTitle: "Show in Marke")?.keyEquivalent == "d")
        func press(_ key: Int) -> Bool {
            search.handle(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [],
                timestamp: 0, windowNumber: panel.windowNumber, context: nil, characters: "",
                charactersIgnoringModifiers: "", isARepeat: false, keyCode: UInt16(key))!)
        }
        let compactWidth = panel.frame.width
        let anchor = panel.frame.maxY
        precondition(press(kVK_Tab))
        let detail = card.subviews.first { view in
            view.subviews.contains { $0 is NSScrollView }
        }!
        precondition(detail.frame.minX > scroll.frame.maxX && card.bounds.contains(detail.frame))
        precondition(panel.frame.width > compactWidth && panel.frame.maxY == anchor)
        let commands = detail.subviews.compactMap { $0 as? NSScrollView }.last!
        let buttons = commands.documentView!.subviews.compactMap { $0 as? NSButton }
        precondition(buttons.count == 8 && buttons[1].accessibilityLabel() == "Open With…")
        let primaryColor = buttons[0].layer?.backgroundColor
        precondition(primaryColor != nil && press(kVK_DownArrow))
        precondition(buttons[1].layer?.backgroundColor == primaryColor)
        for _ in 2..<buttons.count { precondition(press(kVK_DownArrow)) }
        precondition(commands.documentVisibleRect.contains(buttons.last!.frame))
        precondition(press(kVK_Tab) && !press(kVK_DownArrow))
        precondition(detail.isHidden && panel.frame.width == compactWidth)
        print("PASS split panel, scrollable actions and keyboard highlight")
        search.configureExtra(clipboard: true, limit: 200, style: 0, tiles: true, compact: true, previews: true, winE: false)
        precondition(rows.subviews[3].frame.minY == 0 && rows.subviews[4].frame.minY > 0)
        precondition(rows.subviews[3].frame.maxX <= scroll.frame.width)
        let editorView = field.currentEditor() as! NSTextView
        editorView.setSelectedRange(NSRange(location: editorView.string.utf16.count, length: 0))
        for direction in [#selector(NSResponder.moveLeft(_:)), #selector(NSResponder.moveRight(_:))] {
            precondition(search.control(field, textView: editorView, doCommandBy: direction))
        }
        precondition(search.control(field, textView: editorView, doCommandBy: #selector(NSResponder.moveDown(_:))))
        precondition(press(kVK_Tab) && !detail.isHidden)
        precondition(detail.frame.maxX <= scroll.convert(rows.subviews[6].frame, from: rows).minX + scroll.frame.minX)
        precondition(detail.subviews.contains { ($0 as? NSTextField)?.stringValue == "Report-5.txt" })
        precondition(press(kVK_Escape) && detail.isHidden && panel.isVisible)
        print("PASS four-column tiles, directional navigation and floating preview")
        let filters = card.subviews.compactMap { $0 as? QuickCategories }.first!
        for (segment, count) in [(1, 14), (2, 1), (3, 1)] {
            filters.selectedSegment = segment
            filters.sendAction(filters.action, to: filters.target)
            RunLoop.main.run(until: Date().addingTimeInterval(0.25))
            precondition(rows.subviews.count == count)
        }
        let appMenu = rows.subviews[0].menu(for: click)!
        precondition(appMenu.items.contains { ["Launch", "Activate"].contains($0.title) })
        let suite = UUID().uuidString
        let defaults = UserDefaults(suiteName: suite)!
        let history = QuickHistory(defaults: defaults)
        for index in 0...32 { history.record("/test/\(index)") }
        history.record("/test/30")
        precondition(history.paths.count == 30 && history.paths.first == "/test/30")
        precondition(Set(history.paths).count == 30)
        history.clear()
        precondition(history.paths.isEmpty)
        defaults.removePersistentDomain(forName: suite)
        precondition(!QuickHit(path: "/Volumes/Test/file", folder: false).matches(0, 3))
        print("PASS scrollable results, Open With, app actions, type filters, history and volume scope")
        search.dismissImmediate()
        for index in 1...7 {
            ClipboardStore.shared.addCustom(text: "quick-search-fixture clip \(index)", pinned: index == 1)
        }
        search.configureExtra(clipboard: true, limit: 200, style: 0, tiles: false, compact: true, previews: true, winE: false)
        search.toggle()
        func clips() -> [NSView] {
            rows.subviews.filter { $0.accessibilityLabel()?.hasPrefix("quick-search-fixture clip") == true }
        }
        precondition(clips().count == 5 && rows.subviews.first?.accessibilityLabel() == "quick-search-fixture clip 1")
        field.stringValue = "quick-search-fixture"
        search.controlTextDidChange(Notification(name: NSControl.textDidChangeNotification))
        waitUntil(3) { rows.subviews.count == 21 }
        precondition(clips().count == 5 && rows.subviews[3] === clips().first)
        precondition(rows.subviews[3].menu(for: click)!.items.contains { $0.title == "Copy to Clipboard" })
        precondition(!rows.subviews[0].menu(for: click)!.items.contains { $0.title == "Copy to Clipboard" })
        filters.selectedSegment = 1
        filters.sendAction(filters.action, to: filters.target)
        waitUntil(2) { rows.subviews.count == 14 }
        precondition(clips().isEmpty && rows.subviews.count == 14)
        filters.selectedSegment = 5
        filters.sendAction(filters.action, to: filters.target)
        waitUntil(2) { clips().count == 7 }
        precondition(clips().count == 7)
        filters.selectedSegment = 0
        filters.sendAction(filters.action, to: filters.target)
        waitUntil(2) { clips().count == 5 }
        precondition(clips().count == 5)
        search.configureExtra(clipboard: false, limit: 200, style: 0, tiles: false, compact: true, previews: true, winE: false)
        precondition(clips().isEmpty)
        print("PASS clipboard history on open, mixed results, actions, filters and disable")
        search.configure(false, key, 7)
        precondition(!panel.isVisible && !search.registered)
        search.toggle()
        precondition(!panel.isVisible)
        search.configure(true, "⌃⌥⇧K", 1)
        precondition(search.registered)
        search.configure(false, key, 7)
        search.configure(true, key, 7)
        search.record { value in
            precondition(String(cString: value) == "⌃⌥⇧K")
        }
        let editor = app.windows.first { $0.title == "Quick Search shortcut" }!
        let controls = editor.contentView!.subviews
        let list = controls.compactMap { $0 as? NSPopUpButton }.first!
        let save = controls.compactMap { $0 as? NSButton }.first { $0.title == "Save" }!
        precondition(list.titleOfSelectedItem == "J")
        list.selectItem(withTitle: "K")
        save.performClick(nil)
        precondition(!editor.isVisible && search.registered)
        search.record { _ in fatalError("Cancel must not save") }
        let second = app.windows.first { $0.title == "Quick Search shortcut" && $0.isVisible }!
        precondition(list.titleOfSelectedItem == "K")
        second.close()
        search.configure(false, key, 7)
        print("PASS background panel, key focus, disable, rebind, editor save and cancel")
    }
}
func quickAllowed(_ path: String) -> Bool { true }
