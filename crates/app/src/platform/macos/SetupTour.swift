import AppKit
import ApplicationServices

@MainActor @_cdecl("marke_setup_tour")
func setupTour(_ mode: Int32, _ quick: Bool, _ key: UnsafePointer<CChar>, _ launch: Bool, _ folders: Bool) {
    guard geteuid() != 0 else { return }
    let shortcut = String(cString: key)
    DispatchQueue.main.async {
        guard NSApp.modalWindow == nil else { return }
        SetupTour(mode: Int(mode), quick: quick, shortcut: shortcut, launch: launch, folders: folders).run()
    }
}

@MainActor final class SetupTour: NSObject {
    let panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 560, height: 464),
                        styleMask: [.titled], backing: .buffered, defer: false)
    private let service = NSSwitch(), launch = NSSwitch(), quick = NSSwitch()
    private let mode = NSPopUpButton()
    private let shortcut: String
    private let folders: Bool
    private let originalLogin = loginStatus()
    private let originalMode: Int
    private var step = 0
    private var selection = 0
    private var paths: [String] = []
    private var home = false

    init(mode: Int, quick: Bool, shortcut: String, launch: Bool, folders: Bool) {
        originalMode = mode
        self.shortcut = shortcut
        self.folders = folders
        super.init()
        panel.title = "Marke Setup Tour"
        panel.isReleasedWhenClosed = false
        service.state = originalLogin == 1 ? .on : .off
        service.isEnabled = originalLogin >= 0
        self.launch.state = launch ? .on : .off
        self.quick.state = quick ? .on : .off
        self.mode.addItems(withTitles: ["Off", "Active windows", "All windows"])
        self.mode.selectItem(at: mode)
    }

    func run() {
        drawPage()
        panel.center()
        let result = NSApp.runModal(for: panel)
        panel.orderOut(nil)
        guard result == .OK else { deliver("skip", .setup); return }
        let enabled = service.state == .on
        if enabled != (originalLogin == 1) { setLogin(enabled) }
        let choice: [String: Any] = ["mode": mode.indexOfSelectedItem, "quick": quick.state == .on,
                                    "launch": launch.state == .on, "paths": paths, "home": home]
        if let data = try? JSONSerialization.data(withJSONObject: choice) {
            deliver(String(decoding: data, as: UTF8.self), .setup)
        }
        if originalMode == 0 && mode.indexOfSelectedItem > 0 && !AXIsProcessTrusted() {
            let key = kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String
            _ = AXIsProcessTrustedWithOptions([key: true] as CFDictionary)
        }
    }

    private func position(_ view: NSView, _ x: CGFloat, _ top: CGFloat, _ w: CGFloat, _ h: CGFloat) {
        view.frame = NSRect(x: x, y: 464 - top - h, width: w, height: h)
        panel.contentView!.addSubview(view)
    }

    private func label(_ text: String, _ top: CGFloat, size: CGFloat = 14,
                       weight: NSFont.Weight = .regular, color: NSColor = .labelColor,
                       x: CGFloat = 32, width: CGFloat = 496, height: CGFloat = 22) {
        let field = NSTextField(wrappingLabelWithString: text)
        field.font = .systemFont(ofSize: size, weight: weight)
        field.textColor = color
        position(field, x, top, width, height)
    }

    @discardableResult private func button(_ text: String, _ action: Selector, _ x: CGFloat,
                                           _ top: CGFloat, _ width: CGFloat) -> NSButton {
        let b = NSButton(title: text, target: self, action: action)
        b.bezelStyle = .rounded
        position(b, x, top, width, 32)
        return b
    }

    private func toggle(_ title: String, _ control: NSSwitch, _ top: CGFloat) {
        label(title, top, weight: .medium)
        control.setAccessibilityLabel(title)
        position(control, 484, top - 2, 44, 26)
    }

    private func symbol(_ name: String, _ x: CGFloat, _ top: CGFloat, _ size: CGFloat) {
        let view = NSImageView()
        view.image = NSImage(systemSymbolName: name, accessibilityDescription: nil)
        view.symbolConfiguration = .init(pointSize: size, weight: .medium)
        view.contentTintColor = .controlAccentColor
        position(view, x, top, size + 10, size + 6)
    }

    func drawPage() {
        panel.contentView = NSView(frame: NSRect(x: 0, y: 0, width: 560, height: 464))
        label("MARKE    /    STEP \(step + 1) OF 3", 24, size: 11, weight: .bold, color: .controlAccentColor)
        let titles = ["Keep Marke within reach", "Switch between windows", "Find files from any app"]
        label(titles[step], 50, size: 26, weight: .bold, height: 36)
        let card = NSBox()
        card.boxType = .custom
        card.cornerRadius = 14
        card.borderWidth = 0
        card.fillColor = NSColor.controlAccentColor.withAlphaComponent(0.09)
        position(card, 32, 101, 496, 116)
        switch step {
        case 0:
            symbol("menubar.rectangle", 54, 135, 42)
            label("Sign in   →   Menu bar   →   Open Marke", 132, size: 16, weight: .semibold, x: 126, width: 390)
            label("No window or Dock icon until you open a folder.", 164, size: 13, color: .secondaryLabelColor, x: 126, width: 390)
            label("The service starts at login and keeps enabled shortcuts working after you close the last window. With it off, closing that window quits Marke.", 235, height: 62)
            toggle("Install background service at login", service, 306)
            toggle("Open Marke with ⌘E", launch, 342)
            if originalLogin != 0 && originalLogin != 1 {
                label(originalLogin == 2 ? "Enable the service to review Login Items in System Settings." :
                      "Login service unavailable in this build.", 374, size: 12, color: .secondaryLabelColor)
            }
        case 1:
            for (i, name) in ["Mail", "Notes", "Marke"].enumerated() {
                let x = CGFloat(50 + i * 104)
                let box = NSBox()
                box.boxType = .custom
                box.cornerRadius = 10
                box.fillColor = .controlBackgroundColor
                box.borderWidth = selection == i ? 2 : 0
                box.borderColor = .controlAccentColor
                position(box, x, 117, 92, 84)
                symbol(["envelope", "note.text", "folder"][i], x + 26, 130, 30)
                label(name, 172, size: 12, weight: .medium, x: x + 28, width: 62)
            }
            button("Preview ⌥Tab", #selector(cycle), 369, 143, 142)
            label("Hold Option and tap Tab to move through windows. Release Option to switch. Add Shift to go back, or press Escape to cancel.", 235, height: 60)
            label("Option-Tab", 307, weight: .medium)
            mode.setAccessibilityLabel("Option-Tab window scope")
            position(mode, 324, 300, 208, 32)
            label("Choose All windows to include hidden apps and minimized windows. Switching requires Accessibility access. Reopen Marke after granting it.", 345, size: 13, color: .secondaryLabelColor, height: 54)
        default:
            symbol("magnifyingglass", 52, 119, 20)
            label("PDFs from last week", 122, size: 16, weight: .medium, x: 94, width: 320)
            label(shortcut, 122, size: 14, weight: .semibold, color: .controlAccentColor, x: 404, width: 115)
            symbol("doc.text", 52, 165, 20)
            label("Project brief.pdf     ·     Documents", 169, size: 13, color: .secondaryLabelColor, x: 94, width: 400)
            label("Press \(shortcut) to search by name, type or date. Press Return to open a result or ⌘Return to see the full list in Marke.", 235, height: 62)
            toggle(folders ? "Enable Quick Search" : "Enable Quick Search and local indexing", quick, 305)
            label(folders ? "Your existing search folders stay unchanged. Manage them in Settings → Search." :
                  "If enabled, you’ll choose folders before finishing. You can change them later in Settings → Search.", 345, size: 13, color: .secondaryLabelColor, height: 54)
        }
        button("Skip tour", #selector(skip), 22, 407, 108).keyEquivalent = "\u{1b}"
        if step > 0 { button("Back", #selector(back), 304, 407, 94) }
        button(step == 2 ? "Finish" : "Continue", #selector(next), 401, 407, 135).keyEquivalent = "\r"
    }

    @objc private func cycle() { selection = (selection + 1) % 3; drawPage() }
    @objc private func back() { step -= 1; drawPage() }
    @objc private func skip() { NSApp.stopModal(withCode: .cancel) }
    @objc private func next() {
        if step < 2 { step += 1; drawPage(); return }
        if quick.state == .on && !folders {
            let prompt = NSAlert()
            prompt.messageText = "Where should Marke search?"
            prompt.informativeText = "Choose folders or external drives. My Files indexes your home folder except Library, Applications and hidden folders. macOS may ask for access."
            prompt.addButton(withTitle: "Choose Folders…")
            prompt.addButton(withTitle: "My Files")
            prompt.addButton(withTitle: "Back").keyEquivalent = "\u{1b}"
            switch prompt.runModal() {
            case .alertFirstButtonReturn:
                let picker = NSOpenPanel()
                picker.canChooseDirectories = true
                picker.canChooseFiles = false
                picker.allowsMultipleSelection = true
                picker.prompt = "Index Folders"
                guard picker.runModal() == .OK else { return }
                paths = picker.urls.map(\.path)
            case .alertSecondButtonReturn:
                paths = [NSHomeDirectory()]
                home = true
            default: return
            }
        }
        NSApp.stopModal(withCode: .OK)
    }
}
