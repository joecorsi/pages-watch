import AppKit

let output = CommandLine.arguments[1]
let size = 1024
let image = NSBitmapImageRep(
    bitmapDataPlanes: nil,
    pixelsWide: size,
    pixelsHigh: size,
    bitsPerSample: 8,
    samplesPerPixel: 4,
    hasAlpha: true,
    isPlanar: false,
    colorSpaceName: .deviceRGB,
    bytesPerRow: 0,
    bitsPerPixel: 0
)!

NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: image)
NSGraphicsContext.current?.imageInterpolation = .high

let bounds = CGRect(x: 0, y: 0, width: size, height: size)
NSColor.clear.setFill()
bounds.fill()

let tile = CGRect(x: 40, y: 40, width: 944, height: 944)
let tilePath = NSBezierPath(roundedRect: tile, xRadius: 210, yRadius: 210)
NSColor(calibratedRed: 0.075, green: 0.086, blue: 0.11, alpha: 1).setFill()
tilePath.fill()
NSColor(calibratedRed: 0.22, green: 0.25, blue: 0.31, alpha: 1).setStroke()
tilePath.lineWidth = 10
tilePath.stroke()

let page = NSBezierPath()
page.move(to: CGPoint(x: 300, y: 230))
page.line(to: CGPoint(x: 300, y: 794))
page.curve(to: CGPoint(x: 344, y: 838), controlPoint1: CGPoint(x: 300, y: 814), controlPoint2: CGPoint(x: 320, y: 838))
page.line(to: CGPoint(x: 620, y: 838))
page.line(to: CGPoint(x: 748, y: 710))
page.line(to: CGPoint(x: 748, y: 274))
page.curve(to: CGPoint(x: 704, y: 230), controlPoint1: CGPoint(x: 748, y: 250), controlPoint2: CGPoint(x: 728, y: 230))
page.close()
NSColor(calibratedRed: 0.15, green: 0.18, blue: 0.23, alpha: 1).setFill()
page.fill()
NSColor(calibratedRed: 0.32, green: 0.37, blue: 0.45, alpha: 1).setStroke()
page.lineWidth = 12
page.stroke()

let fold = NSBezierPath()
fold.move(to: CGPoint(x: 620, y: 838))
fold.line(to: CGPoint(x: 620, y: 754))
fold.curve(to: CGPoint(x: 704, y: 670), controlPoint1: CGPoint(x: 620, y: 708), controlPoint2: CGPoint(x: 658, y: 670))
fold.line(to: CGPoint(x: 748, y: 670))
fold.close()
NSColor(calibratedRed: 0.25, green: 0.29, blue: 0.36, alpha: 1).setFill()
fold.fill()

let lineColor = NSColor(calibratedRed: 0.67, green: 0.72, blue: 0.8, alpha: 1)
for y: CGFloat in [650, 570, 490] {
    let line = NSBezierPath(roundedRect: CGRect(x: 390, y: y, width: 245, height: 18), xRadius: 9, yRadius: 9)
    lineColor.setFill()
    line.fill()
}

let badge = CGRect(x: 540, y: 220, width: 260, height: 260)
NSColor(calibratedRed: 0.12, green: 0.72, blue: 0.43, alpha: 1).setFill()
NSBezierPath(ovalIn: badge).fill()
let check = NSBezierPath()
check.move(to: CGPoint(x: 606, y: 352))
check.line(to: CGPoint(x: 660, y: 300))
check.line(to: CGPoint(x: 742, y: 392))
check.lineWidth = 27
check.lineCapStyle = .round
check.lineJoinStyle = .round
NSColor.white.setStroke()
check.stroke()

NSGraphicsContext.restoreGraphicsState()
let png = image.representation(using: .png, properties: [:])!
try png.write(to: URL(fileURLWithPath: output))
