import AppKit
import Carbon

// The login item only holds the hot key registration. ALI reads and draws the
// layout in a separate process that exits after the overlay closes.
final class LayoutShortcut {
    private var hotKey: EventHotKeyRef?
    private var handler: EventHandlerRef?
    private var overlay: Process?

    func run() {
        var type = EventTypeSpec(eventClass: OSType(kEventClassKeyboard),
                                 eventKind: UInt32(kEventHotKeyPressed))
        let context = Unmanaged.passUnretained(self).toOpaque()
        let target = GetApplicationEventTarget()
        guard InstallEventHandler(target, { _, _, context in
            guard let context else { return OSStatus(eventNotHandledErr) }
            Unmanaged<LayoutShortcut>.fromOpaque(context).takeUnretainedValue().showOverlay()
            return noErr
        }, 1, &type, context, &handler) == noErr else {
            NSLog("ALI couldn't listen for the layout shortcut.")
            return
        }
        defer { if let handler { RemoveEventHandler(handler) } }

        let identifier = EventHotKeyID(signature: 0x414C4920, id: 1) // "ALI "
        guard RegisterEventHotKey(UInt32(kVK_ANSI_K), UInt32(controlKey | optionKey),
                                  identifier, target, 0, &hotKey) == noErr else {
            NSLog("ALI couldn't register Control–Option–K for the layout shortcut.")
            return
        }
        defer { if let hotKey { UnregisterEventHotKey(hotKey) } }
        NSApplication.shared.run()
    }

    private func showOverlay() {
        if overlay?.isRunning == true { return }
        let contents = Bundle.main.bundleURL.deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        let process = Process()
        process.executableURL = contents.appendingPathComponent("MacOS/ali")
        process.arguments = ["--show-layout"]
        do {
            try process.run()
            overlay = process
        } catch {
            NSLog("ALI couldn't open the keyboard layout: %@", error.localizedDescription)
        }
    }
}

NSApplication.shared.setActivationPolicy(.accessory)
LayoutShortcut().run()
