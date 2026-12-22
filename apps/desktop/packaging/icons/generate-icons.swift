// Draws the Wavesync app icon and tray glyphs and writes every file the Mac app uses.
//
//   swift apps/desktop/packaging/icons/generate-icons.swift
//
// Every size is drawn natively, with the bars snapped to whole pixels, rather than scaled down.

import CoreGraphics
import Foundation
import ImageIO

let icons = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
let packaging = icons.deletingLastPathComponent()
let assets = packaging.deletingLastPathComponent().appendingPathComponent("assets")
let sRGB = CGColorSpace(name: CGColorSpace.sRGB)!

func color(_ hex: UInt32) -> CGColor {
    let channel = { (shift: UInt32) in CGFloat((hex >> shift) & 0xFF) / 255 }
    return CGColor(colorSpace: sRGB, components: [channel(16), channel(8), channel(0), 1])!
}

struct Palette {
    let top, bottom, bars: CGColor
}

let palettes = [
    "stable": Palette(top: color(0x14B39A), bottom: color(0x055A63), bars: color(0xFFFFFF)),
    "stable-dark": Palette(top: color(0x1E2A2D), bottom: color(0x0B1113), bars: color(0x3FE0C0)),
    "dev": Palette(top: color(0xFF8A4C), bottom: color(0xC43A2B), bars: color(0xFFFFFF)),
    "dev-dark": Palette(top: color(0x33241F), bottom: color(0x150D0B), bars: color(0xFF9A62)),
]

/// Bar heights as a share of the tallest: a waveform whose envelope reads as a "W".
let waveform: [CGFloat] = [1, 0.5, 0.75, 0.5, 1]

func context(_ size: Int) -> CGContext {
    CGContext(
        data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0, space: sRGB,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
}

func fillPill(_ rect: CGRect, in context: CGContext) {
    let radius = min(rect.width, rect.height) / 2
    context.addPath(
        CGPath(roundedRect: rect, cornerWidth: radius, cornerHeight: radius, transform: nil))
    context.fillPath()
}

/// `margin` is the transparent border as a share of the canvas; 100/1024 is Apple's icon grid.
func appIcon(_ palette: Palette, size: Int, margin: CGFloat = 100.0 / 1024) -> CGImage {
    let context = context(size)
    let canvas = CGFloat(size)
    let inset = (canvas * margin).rounded()
    let body = CGRect(x: 0, y: 0, width: canvas, height: canvas).insetBy(dx: inset, dy: inset)
    let radius = body.width * 0.2237

    context.saveGState()
    context.addPath(
        CGPath(roundedRect: body, cornerWidth: radius, cornerHeight: radius, transform: nil))
    context.clip()
    let gradient = CGGradient(
        colorsSpace: sRGB, colors: [palette.top, palette.bottom] as CFArray, locations: [0, 1])!
    context.drawLinearGradient(
        gradient, start: CGPoint(x: body.midX, y: body.maxY),
        end: CGPoint(x: body.midX, y: body.minY), options: [])
    context.restoreGState()

    let bar = max(1, (body.width * 0.1).rounded())
    let gap = max(1, (body.width * 0.055).rounded())
    let count = CGFloat(waveform.count)
    var x = ((canvas - bar * count - gap * (count - 1)) / 2).rounded(.down)
    context.setFillColor(palette.bars)
    for share in waveform {
        // Same parity as the canvas, so the centred bar starts on a whole pixel.
        var height = (body.height * 0.54 * share).rounded()
        if (canvas - height).truncatingRemainder(dividingBy: 2) != 0 { height += 1 }
        fillPill(CGRect(x: x, y: (canvas - height) / 2, width: bar, height: height), in: context)
        x += bar + gap
    }
    return context.makeImage()!
}

enum TrayMark { case none, alert, download }

/// 160 px canvases shown at 18 pt, so one Retina pixel is 160/36 units.
func trayGlyph(_ heights: [CGFloat], color fill: CGColor = color(0xFFFFFF), mark: TrayMark = .none)
    -> CGImage
{
    let context = context(160)
    context.scaleBy(x: 160.0 / 36, y: 160.0 / 36)
    context.setFillColor(fill)
    for (index, share) in heights.enumerated() {
        let height = (13 * share).rounded() * 2
        fillPill(
            CGRect(x: 2 + CGFloat(index) * 7, y: 18 - height / 2, width: 4, height: height),
            in: context)
    }
    switch mark {
    case .none: break
    case .alert:
        fillPill(CGRect(x: 30, y: 13, width: 4, height: 18), in: context)
        fillPill(CGRect(x: 30, y: 5, width: 4, height: 4), in: context)
    case .download:
        fillPill(CGRect(x: 24, y: 5, width: 4, height: 26), in: context)
        context.setStrokeColor(fill)
        context.setLineWidth(4)
        context.setLineCap(.round)
        context.setLineJoin(.round)
        context.addLines(between: [
            CGPoint(x: 20, y: 13), CGPoint(x: 26, y: 7), CGPoint(x: 32, y: 13),
        ])
        context.strokePath()
    }
    return context.makeImage()!
}

func write(_ image: CGImage, to url: URL) {
    let destination = CGImageDestinationCreateWithURL(url as CFURL, "public.png" as CFString, 1, nil)
    guard let destination else { fatalError("Can't write \(url.path)") }
    CGImageDestinationAddImage(destination, image, nil)
    guard CGImageDestinationFinalize(destination) else { fatalError("Can't write \(url.path)") }
}

func writeIcns(_ palette: Palette, to urls: [URL]) throws {
    let iconset = FileManager.default.temporaryDirectory
        .appendingPathComponent("\(UUID().uuidString).iconset")
    try FileManager.default.createDirectory(at: iconset, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: iconset) }
    for points in [16, 32, 128, 256, 512] {
        let name = "icon_\(points)x\(points)"
        write(appIcon(palette, size: points), to: iconset.appendingPathComponent("\(name).png"))
        write(
            appIcon(palette, size: points * 2), to: iconset.appendingPathComponent("\(name)@2x.png"))
    }
    for url in urls {
        let iconutil = Process()
        iconutil.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
        iconutil.arguments = ["-c", "icns", "-o", url.path, iconset.path]
        try iconutil.run()
        iconutil.waitUntilExit()
        guard iconutil.terminationStatus == 0 else { fatalError("iconutil failed for \(url.path)") }
    }
}

for (name, palette) in palettes {
    var icns = [packaging.appendingPathComponent("resources/\(name)/AppIcon.icns")]
    if !name.hasSuffix("-dark") {
        let folder = icons.appendingPathComponent(name)
        icns.append(folder.appendingPathComponent("icon.icns"))
        var pngs = ["32x32": 32, "128x128": 128, "128x128@2x": 256]
        if name == "stable" { pngs.merge(["64x64": 64, "icon": 512]) { $1 } }
        for (file, size) in pngs {
            write(appIcon(palette, size: size), to: folder.appendingPathComponent("\(file).png"))
        }
    }
    try writeIcns(palette, to: icns)
    let picker = name.hasSuffix("-dark") ? name : "\(name)-light"
    write(
        appIcon(palette, size: 128),
        to: assets.appendingPathComponent("product/app-icons/\(picker).png"))
}
// Shown inside the app, without the Dock's margin.
write(
    appIcon(palettes["stable"]!, size: 512, margin: 0.02),
    to: assets.appendingPathComponent("product/anarlog-icon.png"))

// White is a template mask on macOS. The app expects only tray_degraded to have colour.
let tray = [
    "tray_default": trayGlyph(waveform),
    "tray_recording_0": trayGlyph([0.4, 0.8, 1, 0.6, 0.3]),
    "tray_recording_1": trayGlyph([0.7, 0.4, 0.6, 1, 0.6]),
    "tray_recording_2": trayGlyph([0.3, 1, 0.4, 0.7, 0.9]),
    "tray_degraded": trayGlyph(Array(waveform.prefix(4)), color: color(0xF59E0B), mark: .alert),
    "tray_update": trayGlyph(Array(waveform.prefix(2)), mark: .download),
]
for (name, image) in tray {
    write(image, to: assets.appendingPathComponent("tray/\(name).png"))
}
