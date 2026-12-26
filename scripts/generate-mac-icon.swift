#!/usr/bin/env swift
import AppKit
import CoreGraphics
import Foundation
import QuartzCore

// Generates the macOS-styled squircle app icons (electron/icon-mac.png and build/icon.icns)
// from the square source icon (electron/icon.png), following the Apple macOS App Icon Grid
// (824x824 continuous superellipse centered in a 1024x1024 canvas with top-down drop shadow).
//
// Usage:
//   swift scripts/generate-mac-icon.swift [source-icon.png] [out-mac-png] [out-icns]

let args = CommandLine.arguments
let sourcePath = args.count > 1 ? args[1] : "electron/icon.png"
let outMacPngPath = args.count > 2 ? args[2] : "electron/icon-mac.png"
let outIcnsPath = args.count > 3 ? args[3] : "build/icon.icns"

guard let srcImage = NSImage(contentsOfFile: sourcePath),
      let srcCg = srcImage.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
    fputs("Failed to load source icon at \(sourcePath)\n", stderr)
    exit(1)
}

/// Extracts the crisp pixel-art sprite from the source square icon and floods outer background
/// pixels to transparent while preserving dark interior pixels (e.g. the robot's visor).
func extractRobotSprite(from cg: CGImage) -> CGImage {
    let w = cg.width
    let h = cg.height
    let bytesPerRow = w * 4
    var pixels = [UInt8](repeating: 0, count: h * bytesPerRow)
    let cs = CGColorSpaceCreateDeviceRGB()
    guard let ctx = CGContext(
        data: &pixels,
        width: w,
        height: h,
        bitsPerComponent: 8,
        bytesPerRow: bytesPerRow,
        space: cs,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    ) else {
        fatalError("Failed to create pixel inspection context")
    }
    ctx.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h))

    let bgR = pixels[0]
    let bgG = pixels[1]
    let bgB = pixels[2]

    var minX = w, minY = h, maxX = -1, maxY = -1
    for y in 0..<h {
        for x in 0..<w {
            let idx = y * bytesPerRow + x * 4
            let r = pixels[idx], g = pixels[idx + 1], b = pixels[idx + 2], a = pixels[idx + 3]
            if a > 0 && (r != bgR || g != bgG || b != bgB) {
                if x < minX { minX = x }
                if y < minY { minY = y }
                if x > maxX { maxX = x }
                if y > maxY { maxY = y }
            }
        }
    }

    guard maxX >= minX, maxY >= minY,
          let cropped = cg.cropping(to: CGRect(x: minX, y: minY, width: maxX - minX + 1, height: maxY - minY + 1)) else {
        return cg
    }

    let cw = cropped.width
    let ch = cropped.height
    let cBytesPerRow = cw * 4
    var cPixels = [UInt8](repeating: 0, count: ch * cBytesPerRow)
    guard let cCtx = CGContext(
        data: &cPixels,
        width: cw,
        height: ch,
        bitsPerComponent: 8,
        bytesPerRow: cBytesPerRow,
        space: cs,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    ) else {
        return cropped
    }
    cCtx.draw(cropped, in: CGRect(x: 0, y: 0, width: cw, height: ch))

    func isBg(_ x: Int, _ y: Int) -> Bool {
        let i = y * cBytesPerRow + x * 4
        return cPixels[i] == bgR && cPixels[i + 1] == bgG && cPixels[i + 2] == bgB
    }

    var visited = [Bool](repeating: false, count: cw * ch)
    var queue: [(Int, Int)] = []
    queue.reserveCapacity(cw * ch / 2)

    for x in 0..<cw {
        if isBg(x, 0) { visited[x] = true; queue.append((x, 0)) }
        if isBg(x, ch - 1) { visited[(ch - 1) * cw + x] = true; queue.append((x, ch - 1)) }
    }
    for y in 0..<ch {
        if isBg(0, y) && !visited[y * cw] { visited[y * cw] = true; queue.append((0, y)) }
        if isBg(cw - 1, y) && !visited[y * cw + (cw - 1)] { visited[y * cw + (cw - 1)] = true; queue.append((cw - 1, y)) }
    }

    var head = 0
    let dirs = [(1, 0), (-1, 0), (0, 1), (0, -1)]
    while head < queue.count {
        let (cx, cy) = queue[head]
        head += 1
        let idx = cy * cBytesPerRow + cx * 4
        cPixels[idx] = 0
        cPixels[idx + 1] = 0
        cPixels[idx + 2] = 0
        cPixels[idx + 3] = 0
        for (dx, dy) in dirs {
            let nx = cx + dx, ny = cy + dy
            if nx >= 0, nx < cw, ny >= 0, ny < ch {
                let vIdx = ny * cw + nx
                if !visited[vIdx] && isBg(nx, ny) {
                    visited[vIdx] = true
                    queue.append((nx, ny))
                }
            }
        }
    }

    return cCtx.makeImage() ?? cropped
}

let robotSprite = extractRobotSprite(from: srcCg)

struct StarSpec {
    let x: CGFloat
    let y: CGFloat
    let radius: CGFloat
    let alpha: CGFloat
    let warm: Bool
    let twinkle: Bool
    let minSize: Int
}

// Hand-placed in the negative space around Roger's 14x14 silhouette (tile normalized 0...1)
// so stars never crowd the antenna, ears, or visor.
let spaceStars: [StarSpec] = [
    // Primary crisp accents (visible from 128px+)
    StarSpec(x: 0.17, y: 0.21, radius: 3.1, alpha: 0.62, warm: false, twinkle: true, minSize: 128),
    StarSpec(x: 0.83, y: 0.18, radius: 2.7, alpha: 0.54, warm: false, twinkle: true, minSize: 128),
    StarSpec(x: 0.14, y: 0.72, radius: 2.4, alpha: 0.48, warm: false, twinkle: false, minSize: 128),
    StarSpec(x: 0.86, y: 0.74, radius: 2.6, alpha: 0.50, warm: false, twinkle: false, minSize: 128),
    StarSpec(x: 0.30, y: 0.12, radius: 2.2, alpha: 0.46, warm: false, twinkle: false, minSize: 128),
    StarSpec(x: 0.72, y: 0.89, radius: 2.2, alpha: 0.42, warm: true, twinkle: false, minSize: 128),
    StarSpec(x: 0.25, y: 0.86, radius: 2.0, alpha: 0.38, warm: false, twinkle: false, minSize: 128),
    StarSpec(x: 0.89, y: 0.41, radius: 2.1, alpha: 0.40, warm: false, twinkle: false, minSize: 128),

    // Delicate micro-starfield specks (256px+ only to avoid noise at smaller sizes)
    StarSpec(x: 0.09, y: 0.34, radius: 1.5, alpha: 0.34, warm: false, twinkle: false, minSize: 256),
    StarSpec(x: 0.23, y: 0.31, radius: 1.2, alpha: 0.28, warm: false, twinkle: false, minSize: 256),
    StarSpec(x: 0.37, y: 0.20, radius: 1.4, alpha: 0.30, warm: false, twinkle: false, minSize: 256),
    StarSpec(x: 0.63, y: 0.13, radius: 1.5, alpha: 0.32, warm: false, twinkle: false, minSize: 256),
    StarSpec(x: 0.71, y: 0.24, radius: 1.3, alpha: 0.28, warm: false, twinkle: false, minSize: 256),
    StarSpec(x: 0.91, y: 0.27, radius: 1.4, alpha: 0.30, warm: false, twinkle: false, minSize: 256),
    StarSpec(x: 0.79, y: 0.34, radius: 1.2, alpha: 0.26, warm: false, twinkle: false, minSize: 256),
    StarSpec(x: 0.11, y: 0.50, radius: 1.4, alpha: 0.30, warm: false, twinkle: false, minSize: 256),
    StarSpec(x: 0.90, y: 0.56, radius: 1.3, alpha: 0.28, warm: false, twinkle: false, minSize: 256),
    StarSpec(x: 0.18, y: 0.80, radius: 1.3, alpha: 0.28, warm: true, twinkle: false, minSize: 256),
    StarSpec(x: 0.08, y: 0.61, radius: 1.2, alpha: 0.24, warm: false, twinkle: false, minSize: 256),
    StarSpec(x: 0.81, y: 0.83, radius: 1.5, alpha: 0.32, warm: false, twinkle: false, minSize: 256),
    StarSpec(x: 0.60, y: 0.92, radius: 1.2, alpha: 0.25, warm: false, twinkle: false, minSize: 256),
    StarSpec(x: 0.41, y: 0.91, radius: 1.3, alpha: 0.26, warm: false, twinkle: false, minSize: 256),
    StarSpec(x: 0.14, y: 0.12, radius: 1.2, alpha: 0.26, warm: false, twinkle: false, minSize: 256),
    StarSpec(x: 0.91, y: 0.12, radius: 1.2, alpha: 0.24, warm: false, twinkle: false, minSize: 256),
    StarSpec(x: 0.32, y: 0.78, radius: 1.1, alpha: 0.22, warm: false, twinkle: false, minSize: 256),
    StarSpec(x: 0.68, y: 0.77, radius: 1.1, alpha: 0.22, warm: false, twinkle: false, minSize: 256),
]

func renderSpaceDetails(tilePixels: Int, iconSize: Int) -> CGImage? {
    guard iconSize >= 128 else { return nil }
    let w = tilePixels
    let s = CGFloat(w)
    let scale = s / 824.0
    let colorSpace = CGColorSpace(name: CGColorSpace.sRGB)!
    guard let ctx = CGContext(
        data: nil,
        width: w,
        height: w,
        bitsPerComponent: 8,
        bytesPerRow: 0,
        space: colorSpace,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    ) else {
        return nil
    }

    ctx.clear(CGRect(x: 0, y: 0, width: s, height: s))
    ctx.setAllowsAntialiasing(true)
    ctx.setShouldAntialias(true)

    // Flip to top-left origin to match the tile layout coordinates
    ctx.translateBy(x: 0, y: s)
    ctx.scaleBy(x: 1, y: -1)

    // Subtle pixel-faithful starfield specks
    let coolRgb: (CGFloat, CGFloat, CGFloat) = (0.835, 0.871, 0.976)
    let warmRgb: (CGFloat, CGFloat, CGFloat) = (0.918, 0.824, 0.573)
    for star in spaceStars where iconSize >= star.minSize {
        let sx = star.x * s
        let sy = star.y * s
        let r = max(0.85, star.radius * scale)
        let rgb = star.warm ? warmRgb : coolRgb
        let alpha = iconSize >= 256 ? star.alpha : star.alpha * 0.78

        if star.twinkle && iconSize >= 256 {
            let arm = r * 2.7
            let thick = max(0.9, r * 0.68)
            ctx.setFillColor(CGColor(srgbRed: rgb.0, green: rgb.1, blue: rgb.2, alpha: alpha * 0.30))
            ctx.fill(CGRect(x: sx - arm, y: sy - thick * 0.5, width: arm * 2.0, height: thick))
            ctx.fill(CGRect(x: sx - thick * 0.5, y: sy - arm, width: thick, height: arm * 2.0))
        }

        ctx.setFillColor(CGColor(srgbRed: rgb.0, green: rgb.1, blue: rgb.2, alpha: alpha))
        ctx.fillEllipse(in: CGRect(x: sx - r, y: sy - r, width: r * 2.0, height: r * 2.0))
    }

    return ctx.makeImage()
}

func renderMacIcon(size: Int) -> CGImage {
    let s = CGFloat(size)
    let scale = s / 1024.0

    // Apple macOS HIG App Icon Grid: 824x824 continuous squircle centered in 1024x1024
    let tileMargin = 100.0 * scale
    let tileSize = 824.0 * scale
    let cornerRadius = 185.4 * scale // 22.5% continuous superellipse curvature

    let colorSpace = CGColorSpace(name: CGColorSpace.sRGB)!
    guard let ctx = CGContext(
        data: nil,
        width: size,
        height: size,
        bitsPerComponent: 8,
        bytesPerRow: 0,
        space: colorSpace,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    ) else {
        fatalError("Failed to create render context")
    }

    ctx.clear(CGRect(x: 0, y: 0, width: s, height: s))

    let rootLayer = CALayer()
    rootLayer.frame = CGRect(x: 0, y: 0, width: s, height: s)
    rootLayer.isGeometryFlipped = true

    // Soft downward macOS HIG drop shadow (in flipped Quartz rendering, negative height shifts shadow downward)
    let shadowLayer = CALayer()
    shadowLayer.frame = CGRect(x: tileMargin, y: tileMargin, width: tileSize, height: tileSize)
    shadowLayer.cornerRadius = cornerRadius
    shadowLayer.cornerCurve = .continuous
    shadowLayer.backgroundColor = CGColor(srgbRed: 0.047, green: 0.071, blue: 0.125, alpha: 1.0)
    shadowLayer.shadowColor = CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 1.0)
    shadowLayer.shadowOpacity = 0.36
    shadowLayer.shadowOffset = CGSize(width: 0, height: -12.0 * scale)
    shadowLayer.shadowRadius = 16.0 * scale
    rootLayer.addSublayer(shadowLayer)

    // Clipped continuous squircle tile
    let tileLayer = CALayer()
    tileLayer.frame = CGRect(x: tileMargin, y: tileMargin, width: tileSize, height: tileSize)
    tileLayer.cornerRadius = cornerRadius
    tileLayer.cornerCurve = .continuous
    tileLayer.masksToBounds = true

    // Deep cosmic navy gradient (220deg hue, true complement to Roger's 40deg amber-gold)
    let bgGradient = CAGradientLayer()
    bgGradient.frame = tileLayer.bounds
    bgGradient.colors = [
        CGColor(srgbRed: 0.075, green: 0.110, blue: 0.188, alpha: 1.0), // #131C30 cosmic navy top
        CGColor(srgbRed: 0.047, green: 0.071, blue: 0.125, alpha: 1.0), // #0C1220 deep navy mid
        CGColor(srgbRed: 0.027, green: 0.043, blue: 0.078, alpha: 1.0), // #070B14 night void bottom
    ]
    bgGradient.locations = [0.0, 0.54, 1.0]
    bgGradient.startPoint = CGPoint(x: 0.5, y: 0.0)
    bgGradient.endPoint = CGPoint(x: 0.5, y: 1.0)
    tileLayer.addSublayer(bgGradient)

    // Soft radial complementary blue glow from the upper-left corner; no amber halo so gold and navy stay clean
    let nebulaLayer = CAGradientLayer()
    nebulaLayer.type = .radial
    nebulaLayer.frame = tileLayer.bounds
    nebulaLayer.colors = [
        CGColor(srgbRed: 0.247, green: 0.373, blue: 0.639, alpha: 0.26), // #3F5FA3 221deg slate-navy
        CGColor(srgbRed: 0.173, green: 0.261, blue: 0.479, alpha: 0.094),
        CGColor(srgbRed: 0.099, green: 0.149, blue: 0.320, alpha: 0.0),
    ]
    nebulaLayer.locations = [0.0, 0.48, 1.0]
    nebulaLayer.startPoint = CGPoint(x: 0.28, y: 0.18)
    nebulaLayer.endPoint = CGPoint(x: 0.96, y: 0.86)
    tileLayer.addSublayer(nebulaLayer)

    // Delicate micro-starfield specks (scaled out below 128px so small icons stay crisp)
    let tilePixels = max(1, Int(round(tileSize)))
    if let spaceOverlay = renderSpaceDetails(tilePixels: tilePixels, iconSize: size) {
        let spaceLayer = CALayer()
        spaceLayer.frame = tileLayer.bounds
        spaceLayer.contents = spaceOverlay
        tileLayer.addSublayer(spaceLayer)
    }

    let spriteMax = CGFloat(max(robotSprite.width, robotSprite.height))
    let spriteScale = (576.0 * scale) / spriteMax
    let robotW = round(CGFloat(robotSprite.width) * spriteScale)
    let robotH = round(CGFloat(robotSprite.height) * spriteScale)
    let robotX = round((tileSize - robotW) / 2.0)
    let robotY = round((tileSize - robotH) / 2.0)

    let robotLayer = CALayer()
    robotLayer.frame = CGRect(x: robotX, y: robotY, width: robotW, height: robotH)
    robotLayer.contents = robotSprite
    robotLayer.magnificationFilter = .nearest
    robotLayer.minificationFilter = size >= 128 ? .nearest : .trilinear
    robotLayer.shadowColor = CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 1.0)
    robotLayer.shadowOpacity = 0.52
    robotLayer.shadowOffset = CGSize(width: 0, height: -10.0 * scale)
    robotLayer.shadowRadius = 15.0 * scale
    tileLayer.addSublayer(robotLayer)

    // Subtle cool top-lit specular inner rim so the dark squircle reads cleanly against dark Docks too
    let rimGradient = CAGradientLayer()
    rimGradient.frame = tileLayer.bounds
    rimGradient.colors = [
        CGColor(srgbRed: 0.800, green: 0.840, blue: 1.0, alpha: 0.28),
        CGColor(srgbRed: 0.720, green: 0.770, blue: 1.0, alpha: 0.11),
        CGColor(srgbRed: 0.650, green: 0.700, blue: 0.95, alpha: 0.06),
    ]
    rimGradient.locations = [0.0, 0.45, 1.0]
    rimGradient.startPoint = CGPoint(x: 0.5, y: 0.0)
    rimGradient.endPoint = CGPoint(x: 0.5, y: 1.0)

    let rimStrokeWidth = max(1.0, 3.0 * scale)
    let rimMask = CALayer()
    rimMask.frame = tileLayer.bounds
    rimMask.cornerRadius = cornerRadius
    rimMask.cornerCurve = .continuous
    rimMask.borderWidth = rimStrokeWidth
    rimMask.borderColor = CGColor(srgbRed: 1.0, green: 1.0, blue: 1.0, alpha: 1.0)
    rimGradient.mask = rimMask
    tileLayer.addSublayer(rimGradient)

    rootLayer.addSublayer(tileLayer)

    ctx.saveGState()
    ctx.translateBy(x: 0, y: s)
    ctx.scaleBy(x: 1, y: -1)
    rootLayer.render(in: ctx)
    ctx.restoreGState()

    guard let outImage = ctx.makeImage() else {
        fatalError("Failed to create output image")
    }
    return outImage
}

func savePNG(_ image: CGImage, to path: String) {
    let url = URL(fileURLWithPath: path)
    let rep = NSBitmapImageRep(cgImage: image)
    guard let data = rep.representation(using: .png, properties: [:]) else {
        fatalError("Failed to encode PNG for \(path)")
    }
    do {
        try data.write(to: url)
    } catch {
        fatalError("Failed to write PNG to \(path): \(error)")
    }
}

// 1. Write 512x512 Mac Dock PNG (retina-sharp for Dock/Cmd+Tab while keeping repo file small)
let macMaster1024 = renderMacIcon(size: 1024)
let macDock512 = renderMacIcon(size: 512)
savePNG(macDock512, to: outMacPngPath)

// 2. Build complete macOS .iconset and compile .icns via iconutil
let tmpDir = FileManager.default.temporaryDirectory
    .appendingPathComponent("roger-icon-\(UUID().uuidString).iconset")
try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
defer { try? FileManager.default.removeItem(at: tmpDir) }

let iconsetSpecs: [(String, Int)] = [
    ("icon_16x16.png", 16),
    ("icon_16x16@2x.png", 32),
    ("icon_32x32.png", 32),
    ("icon_32x32@2x.png", 64),
    ("icon_128x128.png", 128),
    ("icon_128x128@2x.png", 256),
    ("icon_256x256.png", 256),
    ("icon_256x256@2x.png", 512),
    ("icon_512x512.png", 512),
    ("icon_512x512@2x.png", 1024),
]

for (filename, px) in iconsetSpecs {
    let img: CGImage
    if px == 1024 {
        img = macMaster1024
    } else if px == 512 {
        img = macDock512
    } else {
        img = renderMacIcon(size: px)
    }
    savePNG(img, to: tmpDir.appendingPathComponent(filename).path)
}

let proc = Process()
proc.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
proc.arguments = ["-c", "icns", tmpDir.path, "-o", outIcnsPath]
try proc.run()
proc.waitUntilExit()
guard proc.terminationStatus == 0 else {
    fputs("iconutil failed with status \(proc.terminationStatus)\n", stderr)
    exit(proc.terminationStatus)
}

print("Generated \(outMacPngPath) and \(outIcnsPath)")
