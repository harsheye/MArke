// Integration test for the actual panel and Carbon handler, using an isolated
// nonactivating application with no browser windows or user index.
import AppKit
import Carbon.HIToolbox

struct MarkeItem {
    var path: String
    var folder: Bool
}
actor Results {
    static let shared = Results()
    func search(_ query: String, scope: UInt8) throws -> [MarkeItem] { [] }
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
        search.install()
        let key = "⌃⌥⇧J"
        search.configure(true, key, 7)
        precondition(search.registered, "Test shortcut unavailable")
        guard !app.isActive && !app.windows.contains(where: { $0.isVisible }) else { exit(2) }
        // Send a hotkey notification to this test process only. No keystrokes
        // are injected into the system or other applications.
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
