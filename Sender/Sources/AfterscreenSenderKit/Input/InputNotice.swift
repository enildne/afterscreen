import AppKit

/// A short notice over this Mac's screen as input moves between the two Macs
/// Ignores the mouse and takes no focus
final class InputNotice {
    private var panel: NSPanel?
    private var hide: DispatchWorkItem?

    /// `on`: the streamed display, which the receiver shows: the notice goes there when this Mac has it,
    /// else on the screen the pointer is on
    func show(_ text: String, on streamed: [CGDirectDisplayID] = []) {
        hide?.cancel()
        func id(_ s: NSScreen) -> CGDirectDisplayID? { s.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? CGDirectDisplayID }
        let screen = NSScreen.screens.first { s in id(s).map(streamed.contains) ?? false }
            ?? NSScreen.screens.first { NSMouseInRect(NSEvent.mouseLocation, $0.frame, false) } ?? NSScreen.main
        guard let area = screen?.visibleFrame else { return }
        let label = NSTextField(labelWithString: text)
        label.font = .systemFont(ofSize: 20, weight: .medium)
        label.textColor = .white
        label.sizeToFit()
        let size = NSSize(width: label.frame.width + 44, height: label.frame.height + 24)
        let panel = self.panel ?? NSPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.ignoresMouseEvents = true
        panel.level = .statusBar
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
        let box = NSView(frame: NSRect(origin: .zero, size: size))
        box.wantsLayer = true
        box.layer?.backgroundColor = CGColor(gray: 0.08, alpha: 0.85)
        box.layer?.cornerRadius = 12
        label.frame.origin = NSPoint(x: 22, y: 12)
        box.addSubview(label)
        panel.contentView = box
        panel.setFrame(NSRect(x: area.midX - size.width / 2, y: area.minY + 60, width: size.width, height: size.height), display: true)
        panel.alphaValue = 1
        panel.orderFrontRegardless()
        self.panel = panel
        let work = DispatchWorkItem { [weak self] in
            guard let panel = self?.panel else { return }
            NSAnimationContext.runAnimationGroup({ $0.duration = 0.3; panel.animator().alphaValue = 0 }, completionHandler: { panel.orderOut(nil) })
        }
        hide = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.4, execute: work)
    }

    func close() {
        hide?.cancel()
        panel?.orderOut(nil)
    }
}
