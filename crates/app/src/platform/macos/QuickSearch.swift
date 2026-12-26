import AppKit
import Carbon.HIToolbox

enum SearchAction: UInt8 { case search = 0, marke, open, finder, reveal, folder }

private let signature: OSType = 0x4D524B45 // MRKE
private final class SearchPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override func cancelOperation(_ sender: Any?) { orderOut(nil) }
}

@MainActor final class QuickSearch: NSObject, NSTextFieldDelegate, NSWindowDelegate {
    static let shared = QuickSearch()
    private var hotKey: EventHotKeyRef?
    private let panel = SearchPanel(contentRect: NSRect(x: 0, y: 0, width: 660, height: 92),
                                    styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    private let field = NSTextField()
    private let hint = NSTextField(labelWithString: "")
    private let rows = NSStackView()
    private var task: Task<Void, Never>?
    private var hits = [MarkeItem]()
    private var selection = 0
    private var anchor = NSPoint.zero

    private var enabled = false
    private var handlerReady = false
    private var recording = false
    private var shortcut = ""
    private var scope: UInt8 = 7
    var registered: Bool { hotKey != nil }

    // Physical key positions, using the same Carbon virtual codes for recording and registration.
    private let keys: [UInt16: String] = [
        0:"A",1:"S",2:"D",3:"F",4:"H",5:"G",6:"Z",7:"X",8:"C",9:"V",11:"B",
        12:"Q",13:"W",14:"E",15:"R",16:"Y",17:"T",18:"1",19:"2",20:"3",21:"4",
        22:"6",23:"5",25:"9",26:"7",28:"8",29:"0",31:"O",32:"U",34:"I",35:"P",
        37:"L",38:"J",40:"K",45:"N",46:"M",49:"Space"
    ]
    private func combination(_ event: NSEvent) -> String? {
        let flags = event.modifierFlags
        guard let key = keys[event.keyCode],
              !flags.intersection([.command, .control, .option]).isEmpty else { return nil }
        return (flags.contains(.control) ? "⌃" : "") + (flags.contains(.option) ? "⌥" : "") +
            (flags.contains(.shift) ? "⇧" : "") + (flags.contains(.command) ? "⌘" : "") + key
    }

    private func reserve(_ value: String) -> EventHotKeyRef? {
        guard handlerReady, let key = keys.first(where: { value.hasSuffix($0.value) }) else { return nil }
        var modifiers: UInt32 = 0
        for symbol in value.dropLast(key.value.count) {
            switch symbol {
            case "⌃": modifiers |= UInt32(controlKey)
            case "⌥": modifiers |= UInt32(optionKey)
            case "⇧": modifiers |= UInt32(shiftKey)
            case "⌘": modifiers |= UInt32(cmdKey)
            default: return nil
            }
        }
        guard modifiers & ~UInt32(shiftKey) != 0 else { return nil }
        var ref: EventHotKeyRef?
        let status = RegisterEventHotKey(UInt32(key.key), modifiers,
            EventHotKeyID(signature: signature, id: 1), GetApplicationEventTarget(),
            UInt32(kEventHotKeyExclusive), &ref)
        return status == noErr ? ref : nil
    }

    func configure(_ active: Bool, _ value: String, _ filters: UInt8) {
        guard geteuid() != 0 else { return }
        if active != enabled || shortcut != value {
            if let hotKey { UnregisterEventHotKey(hotKey) }
            enabled = active
            shortcut = value
            hotKey = active ? reserve(value) : nil
            if !active && panel.isVisible { dismiss() }
        }
        if scope != filters {
            scope = filters
            if panel.isVisible { update() }
        }
    }

    private var editor: NSPanel?
    private var monitor: Any?
    private var saveKey: (@convention(c) (UnsafePointer<CChar>) -> Void)?
    private var modifiers = [NSButton]()
    private let keyList = NSPopUpButton()
    private let feedback = NSTextField(labelWithString: "")
    private let symbols = ["⌃", "⌥", "⇧", "⌘"]

    private func display(_ value: String) {
        for button in modifiers { button.state = value.contains(button.title) ? .on : .off }
        keyList.selectItem(withTitle: String(value.drop(while: { symbols.contains(String($0)) })))
        changed()
    }

    private var proposed: String {
        modifiers.filter { $0.state == .on }.map(\.title).joined() + (keyList.titleOfSelectedItem ?? "")
    }

    @objc private func changed() {
        feedback.textColor = .secondaryLabelColor
        feedback.stringValue = "New shortcut   \(proposed)"
    }

    @objc private func resetKey() { display("⌃⌥Space") }
    @objc private func cancelKey() { editor?.close() }

    @objc private func applyKey() {
        let value = proposed
        if value == shortcut && registered { cancelKey(); return }
        guard let candidate = reserve(value) else {
            feedback.textColor = .systemRed
            feedback.stringValue = value.contains(where: { "⌃⌥⌘".contains($0) })
                ? "\(value) is unavailable. Try another combination."
                : "Choose Control, Option or Command."
            return
        }
        if let hotKey { UnregisterEventHotKey(hotKey) }
        if !enabled { UnregisterEventHotKey(candidate) }
        hotKey = enabled ? candidate : nil
        shortcut = value
        value.withCString { saveKey?($0) }
        cancelKey()
    }

    func windowWillClose(_ notification: Notification) {
        guard notification.object as? NSPanel === editor else { return }
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
        saveKey = nil
        recording = false
        editor = nil
    }

    func record(_ save: @escaping @convention(c) (UnsafePointer<CChar>) -> Void) {
        guard geteuid() != 0 else { return }
        if let editor { editor.makeKeyAndOrderFront(nil); return }
        let dialog = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 460, height: 208),
                             styleMask: [.titled, .closable], backing: .buffered, defer: false)
        editor = dialog
        dialog.isReleasedWhenClosed = false
        dialog.title = "Quick Search shortcut"
        dialog.delegate = self
        dialog.level = .floating
        dialog.hidesOnDeactivate = false
        let content = dialog.contentView!
        let prompt = NSTextField(labelWithString: "Press a shortcut or choose the keys below.")
        prompt.font = .systemFont(ofSize: 15, weight: .medium)
        prompt.frame = NSRect(x: 22, y: 161, width: 420, height: 24)
        content.addSubview(prompt)
        modifiers = zip(symbols, ["Control", "Option", "Shift", "Command"]).enumerated().map { index, pair in
            let button = NSButton(title: pair.0, target: self, action: #selector(changed))
            button.setButtonType(.pushOnPushOff)
            button.bezelStyle = .regularSquare
            button.font = .systemFont(ofSize: 18)
            button.toolTip = pair.1
            button.setAccessibilityLabel(pair.1)
            button.frame = NSRect(x: CGFloat(24 + 66 * index), y: 108, width: 60, height: 36)
            content.addSubview(button)
            return button
        }
        keyList.removeAllItems()
        keyList.addItems(withTitles: ["Space"] + keys.values.filter { $0 != "Space" }.sorted())
        keyList.frame = NSRect(x: 296, y: 110, width: 140, height: 30)
        keyList.target = self
        keyList.action = #selector(changed)
        content.addSubview(keyList)
        feedback.frame = NSRect(x: 22, y: 72, width: 420, height: 24)
        content.addSubview(feedback)
        for (name, x, action) in [("Use Default", 16, #selector(resetKey)), ("Cancel", 224, #selector(cancelKey)), ("Save", 334, #selector(applyKey))] {
            let button = NSButton(title: name, target: self, action: action)
            button.frame = NSRect(x: CGFloat(x), y: 16, width: name == "Use Default" ? 130 : 110, height: 34)
            if name == "Save" { button.keyEquivalent = "\r" }
            if name == "Cancel" { button.keyEquivalent = "\u{1b}" }
            content.addSubview(button)
        }
        display(shortcut)
        recording = true
        saveKey = save
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let self, self.editor?.isKeyWindow == true,
                  let value = self.combination(event) else { return event }
            self.display(value)
            return nil
        }
        dialog.center()
        NSApp.activate(ignoringOtherApps: true)
        dialog.makeKeyAndOrderFront(nil)
    }

    func install() {
        guard geteuid() != 0 else { return }
        var type = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        let status = InstallEventHandler(GetApplicationEventTarget(), { _, event, _ in
            var id = EventHotKeyID()
            guard GetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
                                    nil, MemoryLayout<EventHotKeyID>.size, nil, &id) == noErr,
                  id.signature == signature else { return OSStatus(eventNotHandledErr) }
            Task { @MainActor in QuickSearch.shared.toggle() }
            return noErr
        }, 1, &type, nil, nil)
        handlerReady = status == noErr
        NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            // The field editor consumes Option-Return as a literal newline.
            if self.panel.isKeyWindow, event.keyCode == kVK_Return || event.keyCode == kVK_ANSI_KeypadEnter,
               !event.modifierFlags.intersection([.option, .command]).isEmpty {
                self.submit(event.modifierFlags)
                return nil
            }
            guard self.registered, !self.recording, self.combination(event) == self.shortcut else { return event }
            if !event.isARepeat { Task { @MainActor in self.toggle() } }
            return nil
        }
        panel.title = "Marke Quick Search"
        panel.level = .floating
        panel.isFloatingPanel = true
        panel.hidesOnDeactivate = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.delegate = self
        let surface = NSVisualEffectView(frame: panel.contentView!.bounds)
        surface.material = .popover
        surface.state = .active
        surface.wantsLayer = true
        surface.layer?.cornerRadius = 18
        surface.layer?.masksToBounds = true
        panel.contentView = surface
        let icon = NSImageView(image: NSImage(systemSymbolName: "magnifyingglass", accessibilityDescription: "Marke")!)
        icon.contentTintColor = .systemOrange
        icon.symbolConfiguration = .init(pointSize: 22, weight: .medium)
        field.font = .systemFont(ofSize: 23)
        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.placeholderString = "Search Marke"
        field.delegate = self
        field.setAccessibilityLabel("Search Marke")
        hint.font = .systemFont(ofSize: 12)
        hint.textColor = .secondaryLabelColor
        rows.orientation = .vertical
        rows.spacing = 2
        rows.alignment = .leading
        for view in [icon, field, hint, rows] as [NSView] {
            view.translatesAutoresizingMaskIntoConstraints = false
            surface.addSubview(view)
        }
        NSLayoutConstraint.activate([
            icon.leadingAnchor.constraint(equalTo: surface.leadingAnchor, constant: 20),
            icon.centerYAnchor.constraint(equalTo: field.centerYAnchor),
            field.leadingAnchor.constraint(equalTo: surface.leadingAnchor, constant: 58),
            field.trailingAnchor.constraint(equalTo: surface.trailingAnchor, constant: -20),
            field.topAnchor.constraint(equalTo: surface.topAnchor, constant: 16),
            rows.topAnchor.constraint(equalTo: surface.topAnchor, constant: 56),
            rows.leadingAnchor.constraint(equalTo: surface.leadingAnchor, constant: 10),
            rows.trailingAnchor.constraint(equalTo: surface.trailingAnchor, constant: -10),
            hint.leadingAnchor.constraint(equalTo: surface.leadingAnchor, constant: 22),
            hint.bottomAnchor.constraint(equalTo: surface.bottomAnchor, constant: -12)
        ])
    }

    func toggle() {
        guard enabled, !recording else { return }
        if panel.isVisible { dismiss(); return }
        guard let screen = NSScreen.screens.first(where: { $0.frame.contains(NSEvent.mouseLocation) }) ?? NSScreen.main else { return }
        let frame = screen.visibleFrame
        anchor = NSPoint(x: frame.midX, y: min(frame.maxY - 12, frame.midY + 220))
        field.stringValue = ""
        update()
        panel.makeKeyAndOrderFront(nil)
        panel.makeFirstResponder(field)
    }

    private func dismiss() {
        task?.cancel()
        panel.orderOut(nil)
    }

    func windowDidResignKey(_ notification: Notification) {
        if panel.isVisible { dismiss() }
    }

    func controlTextDidChange(_ obj: Notification) { update() }
    func control(_ control: NSControl, textView: NSTextView, doCommandBy command: Selector) -> Bool {
        switch command {
        case #selector(NSResponder.cancelOperation(_:)): dismiss()
        case #selector(NSResponder.moveUp(_:)), #selector(NSResponder.moveDown(_:)):
            if !hits.isEmpty {
                selection = (selection + (command == #selector(NSResponder.moveUp(_:)) ? -1 : 1) + hits.count) % hits.count
                highlight()
            }
        case #selector(NSResponder.insertNewline(_:)):
            submit([])
        default: return false
        }
        return true
    }

    private func submit(_ flags: NSEvent.ModifierFlags) {
        let query = field.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { return }
        if flags.contains(.command) || hits.isEmpty {
            dismiss()
            deliver(query, .search)
        } else {
            openResult(hits[selection], reveal: flags.contains(.option))
        }
    }

    private func update() {
        task?.cancel()
        selection = 0
        hits.removeAll()
        for row in rows.arrangedSubviews { row.removeFromSuperview() }
        let query = field.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        hint.stringValue = hotKey == nil ? "Shortcut unavailable · Open from the Marke menu" : "Try “PDFs from last week” or “valor dist folder”     ·     Esc to dismiss"
        resize()
        guard !query.isEmpty else { return }
        hint.stringValue = "Searching…"
        task = Task {
            do {
                try await Task.sleep(for: .milliseconds(110))
                let matches = try await Results.shared.search(query, scope: scope)
                try Task.checkCancellation()
                hits = Array(matches.prefix(7))
                for (i, hit) in hits.enumerated() { append(hit, i) }
                highlight()
                hint.stringValue = hits.isEmpty ? "No matches in the current index · Return to search in Marke" :
                    "↑ ↓  Select      ↩  Open      ⌥↩  Show in Finder      ⌘↩  All results      Esc  Close"
                resize()
            } catch {
                if !Task.isCancelled { hint.stringValue = "Index unavailable · Check Search settings in Marke" }
            }
        }
    }

    private func resize() {
        let height = CGFloat(92 + hits.count * 50)
        panel.setFrame(NSRect(x: anchor.x - 330, y: anchor.y - height, width: 660, height: height), display: true)
    }

    private func append(_ hit: MarkeItem, _ index: Int) {
        let url = URL(fileURLWithPath: hit.path, isDirectory: hit.folder)
        let button = NSButton(title: "", target: self, action: #selector(choose(_:)))
        button.tag = index
        button.isBordered = false
        button.wantsLayer = true
        button.layer?.cornerRadius = 9
        button.setAccessibilityLabel(url.lastPathComponent)
        let icon = NSImageView(image: NSWorkspace.shared.icon(forFile: hit.path))
        icon.frame = NSRect(x: 12, y: 8, width: 32, height: 32)
        button.addSubview(icon)
        for (title, y, size) in [(url.lastPathComponent, 5, 15), ((url.deletingLastPathComponent().path as NSString).abbreviatingWithTildeInPath, 25, 12)] {
            let label = NSTextField(labelWithString: title)
            label.font = .systemFont(ofSize: CGFloat(size))
            label.textColor = size == 15 ? .labelColor : .secondaryLabelColor
            label.lineBreakMode = .byTruncatingMiddle
            label.frame = NSRect(x: 56, y: CGFloat(y), width: 570, height: 19)
            button.addSubview(label)
        }
        rows.addArrangedSubview(button)
        button.widthAnchor.constraint(equalToConstant: 640).isActive = true
        button.heightAnchor.constraint(equalToConstant: 48).isActive = true
    }

    private func highlight() {
        for row in rows.arrangedSubviews {
            row.layer?.backgroundColor = row.tag == selection ? NSColor.systemOrange.withAlphaComponent(0.22).cgColor : nil
        }
    }

    @objc private func choose(_ sender: NSButton) {
        guard hits.indices.contains(sender.tag) else { return }
        openResult(hits[sender.tag], reveal: NSApp.currentEvent?.modifierFlags.contains(.option) == true)
    }

    private func openResult(_ hit: MarkeItem, reveal: Bool) {
        dismiss()
        deliver(hit.path, reveal ? .finder : (hit.folder ? .marke : .open))
    }
}

@MainActor @_cdecl("marke_quick_search")
func quickSearch() { DispatchQueue.main.async { QuickSearch.shared.toggle() } }

@MainActor @_cdecl("marke_configure_quick")
func configureQuick(_ enabled: Bool, _ key: UnsafePointer<CChar>, _ scope: UInt8) {
    QuickSearch.shared.configure(enabled, String(cString: key), scope)
}

@MainActor @_cdecl("marke_registered")
func registered() -> Bool { QuickSearch.shared.registered }

@MainActor @_cdecl("marke_record")
func record(_ save: @escaping @convention(c) (UnsafePointer<CChar>) -> Void) {
    DispatchQueue.main.async { QuickSearch.shared.record(save) }
}

import ServiceManagement

private let loginItem = SMAppService.loginItem(identifier: "local.doomsday.Arke.Login")

@MainActor @_cdecl("marke_login_status")
func loginStatus() -> Int32 {
    if geteuid() == 0 { return -1 }
    switch loginItem.status {
    case .enabled: return 1
    case .requiresApproval: return 2
    case .notRegistered: return 0
    default: return -1
    }
}

@MainActor @_cdecl("marke_login_set")
func setLogin(_ enabled: Bool) {
    guard geteuid() != 0 else { return }
    do {
        if enabled {
            if loginItem.status != .requiresApproval { try loginItem.register() }
            if loginItem.status == .requiresApproval {
                SMAppService.openSystemSettingsLoginItems()
            }
        } else {
            try loginItem.unregister()
        }
    } catch {
        DispatchQueue.main.async {
            let alert = NSAlert()
            alert.messageText = "Couldn’t change Start Marke at login"
            alert.informativeText = error.localizedDescription
            alert.addButton(withTitle: "OK")
            alert.addButton(withTitle: "Open Login Items")
            if alert.runModal() == .alertSecondButtonReturn {
                SMAppService.openSystemSettingsLoginItems()
            }
        }
    }
}
