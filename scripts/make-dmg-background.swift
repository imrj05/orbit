#!/usr/bin/env swift
//
// Draw the DMG install window's background: assets/icons/dmg-background.tiff.
//
// Usage (macOS, from the repo root; re-run after editing, the output is
// checked in):
//   swift scripts/make-dmg-background.swift
//
// Finder draws the icons, their names and the title bar; this art is only what
// sits behind them, and has to agree with the icon positions in
// `scripts/make-dmg.sh`.
//
// The instruction is set in Sora, the website's article and heading face
// (scripts/fonts/, OFL). Finder sets the icon names in the system font; nothing
// in a disk image can change that.
//
// The TIFF holds a 1x and a 2x picture, and Finder picks the one for the screen.
//
import AppKit

let output = CommandLine.arguments.dropFirst().first ?? "assets/icons/dmg-background.tiff"

// Points, from the top-left of the window's content area. The art is taller
// than that area (the window is 400pt with its title bar), so a title bar of
// any height shows art to the bottom edge instead of a strip of white.
let width = 800
let height = 400
let titleY: CGFloat = 54
/// The icons are centred on 180. The chevrons sit lower, between the icon's
/// centre and that of the icon with its name.
let chevronY: CGFloat = 193

/// A soft patch of colour: full at its centre, gone well before the icons.
struct Glow {
    let x, y, rx, ry: Double
    let color: (Double, Double, Double)
    let strength: Double
}

let base = (247.0, 247.0, 247.0)
let pink = (250.0, 206.0, 250.0)
let butter = (241.0, 236.0, 208.0)
let peach = (250.0, 226.0, 202.0)
let mist = (197.0, 212.0, 237.0)
let sky = (182.0, 208.0, 240.0)
let ice = (206.0, 229.0, 232.0)
let glows = [
    // Along the top: pink corners, running through peach into pale yellow.
    Glow(x: 130, y: -6, rx: 48, ry: 34, color: butter, strength: 0.95),
    Glow(x: 640, y: -6, rx: 48, ry: 34, color: butter, strength: 0.95),
    Glow(x: 92, y: -6, rx: 22, ry: 38, color: peach, strength: 0.6),
    Glow(x: 688, y: -6, rx: 30, ry: 40, color: peach, strength: 0.85),
    Glow(x: 4, y: -10, rx: 46, ry: 50, color: pink, strength: 0.9),
    Glow(x: 796, y: -10, rx: 50, ry: 50, color: pink, strength: 1),
    // Along the bottom: blue the whole way across, deeper under each icon.
    Glow(x: 400, y: 400, rx: 4000, ry: 46, color: mist, strength: 0.92),
    Glow(x: 130, y: 400, rx: 100, ry: 44, color: sky, strength: 0.42),
    Glow(x: 670, y: 400, rx: 100, ry: 44, color: sky, strength: 0.42),
    Glow(x: 0, y: 380, rx: 44, ry: 42, color: ice, strength: 0.4),
    Glow(x: 800, y: 380, rx: 44, ry: 42, color: ice, strength: 0.4),
]

/// Sora at `weight` (the bundled file is the variable font).
func sora(_ size: CGFloat, weight: CGFloat) -> NSFont {
    let file = URL(fileURLWithPath: "scripts/fonts/Sora-latin.woff2")
    guard let face = (CTFontManagerCreateFontDescriptorsFromURL(file as CFURL)
        as? [CTFontDescriptor])?.first
    else { fatalError("cannot read \(file.path); run this from the repo root") }
    let weightAxis = 0x7767_6874  // 'wght'
    return CTFontCreateWithFontDescriptor(
        CTFontDescriptorCreateCopyWithVariation(face, weightAxis as CFNumber, weight), size, nil)
}

/// One picture at `scale` pixels per point.
func draw(scale: Int) -> NSBitmapImageRep {
    let w = width * scale
    let h = height * scale
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: w, pixelsHigh: h, bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: w * 4, bitsPerPixel: 32)!
        .retagging(with: .sRGB)!
    let pixels = rep.bitmapData!

    // A fixed seed, so running this twice writes the same file.
    var seed: UInt64 = 0x9E37_79B9_7F4A_7C15
    func noise() -> Double {
        seed ^= seed << 13
        seed ^= seed >> 7
        seed ^= seed << 17
        return Double(seed % 1024) / 1024
    }

    for py in 0..<h {
        let y = (Double(py) + 0.5) / Double(scale)
        for px in 0..<w {
            let x = (Double(px) + 0.5) / Double(scale)
            var (r, g, b) = base
            for glow in glows {
                let dx = (x - glow.x) / glow.rx
                let dy = (y - glow.y) / glow.ry
                let a = glow.strength * exp(-0.5 * (dx * dx + dy * dy))
                r += (glow.color.0 - r) * a
                g += (glow.color.1 - g) * a
                b += (glow.color.2 - b) * a
            }
            // Dithered: a gradient this faint shows bands at 8 bits.
            let at = (py * w + px) * 4
            pixels[at] = UInt8(min(255, r + noise()))
            pixels[at + 1] = UInt8(min(255, g + noise()))
            pixels[at + 2] = UInt8(min(255, b + noise()))
            pixels[at + 3] = 255
        }
    }

    let context = NSGraphicsContext(bitmapImageRep: rep)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = context
    context.cgContext.scaleBy(x: CGFloat(scale), y: CGFloat(scale))

    // "To install, drag Orbit Pi to Applications": the two names are the things
    // on screen, so they carry the weight.
    let quiet: [NSAttributedString.Key: Any] = [
        .font: sora(15.5, weight: 400),
        .foregroundColor: NSColor(white: 0.37, alpha: 1),
    ]
    let strong: [NSAttributedString.Key: Any] = [
        .font: sora(15.5, weight: 600),
        .foregroundColor: NSColor.black,
    ]
    let title = NSMutableAttributedString()
    for (text, style) in [
        ("To install, drag ", quiet), ("Orbit Pi", strong),
        (" to ", quiet), ("Applications", strong),
    ] {
        title.append(NSAttributedString(string: text, attributes: style))
    }
    let size = title.size()
    title.draw(
        at: NSPoint(
            x: (CGFloat(width) - size.width) / 2,
            y: CGFloat(height) - titleY - size.height / 2))

    // Three chevrons, darkening towards Applications.
    let step: CGFloat = 16.5
    for (ix, white) in [0.75, 0.46, 0.0].enumerated() {
        let x = CGFloat(width) / 2 + CGFloat(ix - 1) * step
        let y = CGFloat(height) - chevronY
        let chevron = NSBezierPath()
        chevron.move(to: NSPoint(x: x - 4, y: y + 10))
        chevron.line(to: NSPoint(x: x + 4, y: y))
        chevron.line(to: NSPoint(x: x - 4, y: y - 10))
        chevron.lineWidth = 3.5
        chevron.lineCapStyle = .round
        chevron.lineJoinStyle = .round
        NSColor(white: white, alpha: 1).setStroke()
        chevron.stroke()
    }
    NSGraphicsContext.restoreGraphicsState()

    // Every pixel is opaque, so drop the alpha channel the drawing needed.
    let opaque = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: w, pixelsHigh: h, bitsPerSample: 8,
        samplesPerPixel: 3, hasAlpha: false, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: w * 3, bitsPerPixel: 24)!
        .retagging(with: .sRGB)!
    for at in 0..<(w * h) {
        for channel in 0..<3 {
            opaque.bitmapData![at * 3 + channel] = pixels[at * 4 + channel]
        }
    }
    // The size in points is what marks the second picture as 2x.
    opaque.size = NSSize(width: width, height: height)
    return opaque
}

let tiff = NSBitmapImageRep.representationOfImageReps(
    in: [draw(scale: 1), draw(scale: 2)], using: .tiff,
    properties: [.compressionMethod: NSBitmapImageRep.TIFFCompression.lzw.rawValue])!
try tiff.write(to: URL(fileURLWithPath: output))
print("wrote \(output) (\(tiff.count / 1024) KB)")
