// Draws the icon of the app: a room on a plan, and the light that comes in by its window.
// swift mac/draw-icon.swift FOLDER.iconset && iconutil -c icns FOLDER.iconset -o mac/AppIcon.icns
import AppKit

func draw(_ side: Int) -> Data {
    let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: side, pixelsHigh: side, bitsPerSample: 8, samplesPerPixel: 4,
                                  hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
    let context = NSGraphicsContext.current!.cgContext
    context.scaleBy(x: CGFloat(side) / 1024, y: CGFloat(side) / 1024)
    func color(_ hex: Int, _ alpha: CGFloat = 1) -> NSColor {
        NSColor(red: CGFloat(hex >> 16) / 255, green: CGFloat(hex >> 8 & 255) / 255, blue: CGFloat(hex & 255) / 255, alpha: alpha)
    }
    let tile = NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 185, yRadius: 185)
    NSGraphicsContext.saveGraphicsState()
    let shadow = NSShadow()
    (shadow.shadowOffset, shadow.shadowBlurRadius, shadow.shadowColor) = (NSSize(width: 0, height: -10), 24, .black.withAlphaComponent(0.3))
    shadow.set()
    color(0x1f3354).setFill()
    tile.fill()
    NSGraphicsContext.restoreGraphicsState()
    tile.addClip()
    NSGradient(starting: color(0x31507f), ending: color(0x16253f))!.draw(in: NSRect(x: 100, y: 100, width: 824, height: 824), angle: -90)

    // Light from the window, on the floor.
    let beam = NSBezierPath()
    beam.move(to: NSPoint(x: 418, y: 730))
    beam.line(to: NSPoint(x: 648, y: 730))
    beam.line(to: NSPoint(x: 560, y: 308))
    beam.line(to: NSPoint(x: 308, y: 308))
    beam.close()
    NSGradient(starting: color(0xffd27a), ending: color(0xffb648, 0.28))!.draw(in: beam, angle: -90)

    // Walls, open where the window and the door are.
    color(0xffffff).setStroke()
    let walls = NSBezierPath()
    (walls.lineWidth, walls.lineJoinStyle) = (46, .miter)
    walls.move(to: NSPoint(x: 418, y: 739))
    walls.line(to: NSPoint(x: 285, y: 739))
    walls.line(to: NSPoint(x: 285, y: 285))
    walls.line(to: NSPoint(x: 560, y: 285))
    walls.move(to: NSPoint(x: 648, y: 739))
    walls.line(to: NSPoint(x: 739, y: 739))
    walls.line(to: NSPoint(x: 739, y: 262))
    walls.stroke()
    let pane = NSBezierPath()
    pane.lineWidth = 12
    pane.move(to: NSPoint(x: 418, y: 739))
    pane.line(to: NSPoint(x: 648, y: 739))
    // The door and its swing.
    pane.move(to: NSPoint(x: 733, y: 285))
    pane.appendArc(withCenter: NSPoint(x: 733, y: 285), radius: 170, startAngle: 180, endAngle: 90, clockwise: true)
    pane.stroke()
    return bitmap.representation(using: .png, properties: [:])!
}

let folder = URL(fileURLWithPath: CommandLine.arguments[1])
try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
for size in [16, 32, 128, 256, 512] {
    try draw(size).write(to: folder.appending(path: "icon_\(size)x\(size).png"))
    try draw(size * 2).write(to: folder.appending(path: "icon_\(size)x\(size)@2x.png"))
}
