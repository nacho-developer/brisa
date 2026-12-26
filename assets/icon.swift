// Genera assets/Brisa.icns:  swift assets/icon.swift && iconutil -c icns target/Brisa.iconset -o assets/Brisa.icns
import AppKit
let dir = "target/Brisa.iconset"
try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
func rgb(_ v: Int) -> CGColor { CGColor(srgbRed: CGFloat(v >> 16 & 255) / 255, green: CGFloat(v >> 8 & 255) / 255, blue: CGFloat(v & 255) / 255, alpha: 1) }
for base in [16, 32, 128, 256, 512] { for k in [1, 2] {
    let px = base * k
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8, samplesPerPixel: 4,
                               hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    let c = NSGraphicsContext(bitmapImageRep: rep)!.cgContext
    c.scaleBy(x: CGFloat(px) / 1024, y: CGFloat(px) / 1024)
    c.addPath(CGPath(roundedRect: CGRect(x: 100, y: 100, width: 824, height: 824), cornerWidth: 186, cornerHeight: 186, transform: nil))
    c.clip()
    let g = CGGradient(colorsSpace: nil, colors: [rgb(0x2a3042), rgb(0x0f1117)] as CFArray, locations: [0, 1])!
    c.drawLinearGradient(g, start: CGPoint(x: 0, y: 924), end: CGPoint(x: 0, y: 100), options: [])
    c.setLineCap(.round); c.setLineJoin(.round); c.setLineWidth(72)
    c.setStrokeColor(rgb(0xe4e6ec))
    c.addLines(between: [CGPoint(x: 300, y: 660), CGPoint(x: 450, y: 512), CGPoint(x: 300, y: 364)]); c.strokePath()
    c.setStrokeColor(rgb(0x37c5e8))
    c.move(to: CGPoint(x: 520, y: 372))
    c.addCurve(to: CGPoint(x: 740, y: 372), control1: CGPoint(x: 590, y: 460), control2: CGPoint(x: 670, y: 284)); c.strokePath()
    try rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: "\(dir)/icon_\(base)x\(base)\(k == 2 ? "@2x" : "").png"))
} }
