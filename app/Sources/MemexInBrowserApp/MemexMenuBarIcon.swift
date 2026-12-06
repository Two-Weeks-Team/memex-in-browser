import AppKit

@MainActor
enum MemexMenuBarIcon {
    static let image: NSImage = {
        let size = NSSize(width: 18, height: 18)
        let image = NSImage(size: size, flipped: true) { _ in
            let face = NSBezierPath()
            face.windingRule = .evenOdd
            face.move(to: NSPoint(x: 3.2, y: 10.5))
            face.line(to: NSPoint(x: 3.2, y: 4.0))
            face.curve(to: NSPoint(x: 4.3, y: 3.5),
                       controlPoint1: NSPoint(x: 3.2, y: 3.4), controlPoint2: NSPoint(x: 3.8, y: 3.1))
            face.line(to: NSPoint(x: 6.6, y: 5.4))
            face.curve(to: NSPoint(x: 11.4, y: 5.4),
                       controlPoint1: NSPoint(x: 8.0, y: 5.0), controlPoint2: NSPoint(x: 10.0, y: 5.0))
            face.line(to: NSPoint(x: 13.7, y: 3.5))
            face.curve(to: NSPoint(x: 14.8, y: 4.0),
                       controlPoint1: NSPoint(x: 14.2, y: 3.1), controlPoint2: NSPoint(x: 14.8, y: 3.4))
            face.line(to: NSPoint(x: 14.8, y: 10.5))
            face.curve(to: NSPoint(x: 9.0, y: 15.0),
                       controlPoint1: NSPoint(x: 14.8, y: 13.4), controlPoint2: NSPoint(x: 12.2, y: 15.0))
            face.curve(to: NSPoint(x: 3.2, y: 10.5),
                       controlPoint1: NSPoint(x: 5.8, y: 15.0), controlPoint2: NSPoint(x: 3.2, y: 13.4))
            face.close()
            for x in [6.1, 10.4] {
                let eye = NSRect(x: x, y: 8.9, width: 1.5, height: 2.0)
                face.append(NSBezierPath(roundedRect: eye, xRadius: 0.75, yRadius: 0.75))
            }
            face.appendOval(in: NSRect(x: 8.4, y: 11.45, width: 1.2, height: 0.95))
            let fit = NSAffineTransform()
            fit.translateX(by: 9, yBy: 9)
            fit.scale(by: 1.14)
            fit.translateX(by: -9, yBy: -9)
            face.transform(using: fit as AffineTransform)
            NSColor.black.setFill()
            face.fill()
            return true
        }
        image.isTemplate = true
        image.accessibilityDescription = "Memex in Browser"
        return image
    }()
}
