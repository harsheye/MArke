// Appended to SetupTour.swift by test-setup-tour.sh. Never register a real login item.
enum SearchAction { case setup }
@MainActor var status: Int32 = 0
@MainActor var changes: [Bool] = []
@MainActor var payload = ""
@MainActor func loginStatus() -> Int32 { status }
@MainActor func setLogin(_ enabled: Bool) { changes.append(enabled) }
@MainActor func deliver(_ text: String, _ action: SearchAction) { payload = text }

@main struct TourTests {
    @MainActor static func main() {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        app.finishLaunching()
        SetupTour.exercise()
    }
}

extension SetupTour {
    static func exercise() {
        let tour = SetupTour(mode: 0, quick: false, shortcut: "⌃⌥Space", launch: false, folders: true)
        dispatchPrecondition(condition: .onQueue(.main))
        DispatchQueue.main.async {
            precondition(tour.service.state == .off && tour.launch.state == .off)
            tour.service.state = .on
            tour.next()
            precondition(tour.mode.indexOfSelectedItem == 0)
            tour.cycle()
            precondition(tour.selection == 1 && tour.mode.indexOfSelectedItem == 0)
            tour.back()
            precondition(tour.service.state == .on)
            tour.next()
            tour.next()
            precondition(tour.quick.state == .off)
            tour.quick.state = .on
            tour.next()
        }
        tour.run()
        let result = try! JSONSerialization.jsonObject(with: Data(payload.utf8)) as! [String: Any]
        precondition(changes == [true] && result["quick"] as? Bool == true)
        precondition(result["launch"] as? Bool == false && result["mode"] as? Int == 0)
        status = 1
        let replay = SetupTour(mode: 2, quick: true, shortcut: "⌥Space", launch: true, folders: true)
        DispatchQueue.main.async {
            precondition(replay.service.state == .on && replay.launch.state == .on)
            precondition(replay.mode.indexOfSelectedItem == 2 && replay.quick.state == .on)
            replay.service.state = .off
            replay.skip()
        }
        replay.run()
        precondition(payload == "skip" && changes == [true])
        print("PASS service opt-in, preview, Back, Finish, replay and Skip")
    }
}
