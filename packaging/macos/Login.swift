// Background-only login item. LaunchServices opens the enclosing signed app
// without activating it or creating another instance when it is already open.
import AppKit

let parent = Bundle.main.bundleURL.deletingLastPathComponent()
    .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
guard geteuid() != 0, let id = Bundle(url: parent)?.bundleIdentifier,
      id == "local.doomsday.Arke" else { exit(1) }
guard NSRunningApplication.runningApplications(withBundleIdentifier: id).isEmpty else { exit(0) }

let config = NSWorkspace.OpenConfiguration()
config.activates = false
config.createsNewApplicationInstance = false
config.arguments = ["--background"]
NSWorkspace.shared.openApplication(at: parent, configuration: config) { app, error in
    if let error { NSLog("Marke login failed: %@", error.localizedDescription) }
    exit(app == nil ? 1 : 0)
}
RunLoop.main.run()
