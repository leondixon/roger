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
let outTilePngPath = args.count > 4 ? args[4] : "public/icon.png"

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

struct PixelStarSpec {
    let x: CGFloat
    let y: CGFloat
    let tone: Int
    let warm: Bool
    let twinkle: Bool
}

// Hand-placed in the negative space around Roger's 14x14 silhouette (tile normalized 0...1)
// so pixel stars align cleanly on the 40x40 grid without crowding the antenna, ears, or visor.
let spaceStars: [PixelStarSpec] = [
    PixelStarSpec(x: 0.16, y: 0.20, tone: 2, warm: false, twinkle: true),
    PixelStarSpec(x: 0.84, y: 0.19, tone: 2, warm: false, twinkle: true),
    PixelStarSpec(x: 0.12, y: 0.72, tone: 1, warm: false, twinkle: false),
    PixelStarSpec(x: 0.87, y: 0.74, tone: 2, warm: false, twinkle: false),
    PixelStarSpec(x: 0.30, y: 0.10, tone: 1, warm: false, twinkle: false),
    PixelStarSpec(x: 0.73, y: 0.89, tone: 1, warm: true, twinkle: false),
    PixelStarSpec(x: 0.24, y: 0.87, tone: 0, warm: false, twinkle: false),
    PixelStarSpec(x: 0.90, y: 0.42, tone: 1, warm: false, twinkle: false),
    PixelStarSpec(x: 0.09, y: 0.35, tone: 0, warm: false, twinkle: false),
    PixelStarSpec(x: 0.65, y: 0.11, tone: 0, warm: false, twinkle: false),
    PixelStarSpec(x: 0.17, y: 0.81, tone: 1, warm: true, twinkle: false),
    PixelStarSpec(x: 0.81, y: 0.84, tone: 1, warm: false, twinkle: false),
    PixelStarSpec(x: 0.39, y: 0.92, tone: 0, warm: false, twinkle: false),
    PixelStarSpec(x: 0.62, y: 0.92, tone: 0, warm: false, twinkle: false),
    PixelStarSpec(x: 0.23, y: 0.30, tone: 0, warm: false, twinkle: false),
    PixelStarSpec(x: 0.78, y: 0.33, tone: 0, warm: false, twinkle: false),
]

// Same 4x4 Bayer ordered dither matrix used in src/lib/orbit25/art.ts
let bayerMatrix: [CGFloat] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5]

func bayerDither(_ x: Int, _ y: Int) -> CGFloat {
    return (bayerMatrix[(x & 3) + (y & 3) * 4] + 0.5) / 16.0
}

// True complementary cosmic navy ramp (~220deg hue) opposing Roger's 40deg amber-gold palette
let cosmicNavyBands: [(UInt8, UInt8, UInt8)] = [
    (0x07, 0x0b, 0x14),
    (0x0b, 0x11, 0x1f),
    (0x10, 0x19, 0x2d),
    (0x16, 0x22, 0x3b),
    (0x1d, 0x2d, 0x4d),
]

let coolStarTones: [(UInt8, UInt8, UInt8)] = [
    (0x4b, 0x5c, 0x80),
    (0x82, 0x97, 0xc2),
    (0xd5, 0xe1, 0xf7),
]
let warmStarTone: (UInt8, UInt8, UInt8) = (0xea, 0xd2, 0x92)

// Rasterizes directly into tilePixels x tilePixels via nearest-neighbor cell lookup so
// CoreAnimation's offscreen render(in:) can never blur the pixel sky or star edges.
func renderPixelSpaceSky(tilePixels: Int, iconSize: Int) -> CGImage {
    let grid = iconSize >= 128 ? 40 : (iconSize >= 64 ? 20 : 0)
    var px = [UInt8](repeating: 255, count: tilePixels * tilePixels * 4)

    if grid > 0 {
        var cells = [(UInt8, UInt8, UInt8)](repeating: cosmicNavyBands[0], count: grid * grid)

        func put(_ x: Int, _ y: Int, _ rgb: (UInt8, UInt8, UInt8)) {
            guard x >= 0, x < grid, y >= 0, y < grid else { return }
            cells[y * grid + x] = rgb
        }

        func blend(_ x: Int, _ y: Int, _ rgb: (UInt8, UInt8, UInt8), _ alpha: CGFloat) {
            guard x >= 0, x < grid, y >= 0, y < grid else { return }
            let cur = cells[y * grid + x]
            cells[y * grid + x] = (
                UInt8(max(0, min(255, round(CGFloat(cur.0) * (1.0 - alpha) + CGFloat(rgb.0) * alpha)))),
                UInt8(max(0, min(255, round(CGFloat(cur.1) * (1.0 - alpha) + CGFloat(rgb.1) * alpha)))),
                UInt8(max(0, min(255, round(CGFloat(cur.2) * (1.0 - alpha) + CGFloat(rgb.2) * alpha))))
            )
        }

        let maxBand = CGFloat(cosmicNavyBands.count - 1)
        for y in 0..<grid {
            for x in 0..<grid {
                let nx = (CGFloat(x) + 0.5) / CGFloat(grid)
                let ny = (CGFloat(y) + 0.5) / CGFloat(grid)
                let vert = 1.0 - ny
                let dx = nx - 0.28
                let dy = ny - 0.20
                let rad = max(0.0, 1.0 - sqrt(dx * dx + dy * dy) / 0.85)
                let t = vert * 0.45 + rad * rad * 0.68
                let raw = max(0.0, min(maxBand, t * maxBand))
                let lo = Int(floor(raw))
                let frac = raw - CGFloat(lo)
                let idx = min(cosmicNavyBands.count - 1, lo + (frac > bayerDither(x, y) ? 1 : 0))
                put(x, y, cosmicNavyBands[idx])
            }
        }

        if iconSize >= 128 {
            for (i, star) in spaceStars.enumerated() {
                if iconSize == 128 && i >= 10 { break }
                let sx = Int(floor(star.x * CGFloat(grid)))
                let sy = Int(floor(star.y * CGFloat(grid)))
                let rgb = star.warm ? warmStarTone : coolStarTones[star.tone]
                put(sx, sy, rgb)
                if star.twinkle && iconSize >= 256 {
                    blend(sx - 1, sy, rgb, 0.35)
                    blend(sx + 1, sy, rgb, 0.35)
                    blend(sx, sy - 1, rgb, 0.35)
                    blend(sx, sy + 1, rgb, 0.35)
                }
            }
        }

        for y in 0..<tilePixels {
            let gy = min(grid - 1, (y * grid) / tilePixels)
            for x in 0..<tilePixels {
                let gx = min(grid - 1, (x * grid) / tilePixels)
                let rgb = cells[gy * grid + gx]
                let i = (y * tilePixels + x) * 4
                px[i] = rgb.0
                px[i + 1] = rgb.1
                px[i + 2] = rgb.2
                px[i + 3] = 255
            }
        }
    } else {
        let maxBand = CGFloat(cosmicNavyBands.count - 1)
        for y in 0..<tilePixels {
            for x in 0..<tilePixels {
                let nx = (CGFloat(x) + 0.5) / CGFloat(tilePixels)
                let ny = (CGFloat(y) + 0.5) / CGFloat(tilePixels)
                let vert = 1.0 - ny
                let dx = nx - 0.28
                let dy = ny - 0.20
                let rad = max(0.0, 1.0 - sqrt(dx * dx + dy * dy) / 0.85)
                let t = max(0.0, min(1.0, vert * 0.45 + rad * rad * 0.68)) * maxBand
                let lo = Int(floor(t))
                let hi = min(cosmicNavyBands.count - 1, lo + 1)
                let k = t - CGFloat(lo)
                let c0 = cosmicNavyBands[lo]
                let c1 = cosmicNavyBands[hi]
                let i = (y * tilePixels + x) * 4
                px[i] = UInt8(round(CGFloat(c0.0) * (1.0 - k) + CGFloat(c1.0) * k))
                px[i + 1] = UInt8(round(CGFloat(c0.1) * (1.0 - k) + CGFloat(c1.1) * k))
                px[i + 2] = UInt8(round(CGFloat(c0.2) * (1.0 - k) + CGFloat(c1.2) * k))
                px[i + 3] = 255
            }
        }
    }

    let colorSpace = CGColorSpace(name: CGColorSpace.sRGB)!
    let provider = CGDataProvider(data: Data(px) as CFData)!
    return CGImage(
        width: tilePixels,
        height: tilePixels,
        bitsPerComponent: 8,
        bitsPerPixel: 32,
        bytesPerRow: tilePixels * 4,
        space: colorSpace,
        bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
        provider: provider,
        decode: nil,
        shouldInterpolate: false,
        intent: .defaultIntent
    )!
}

func makeTileLayer(tileSize: CGFloat, iconSize: Int, scale: CGFloat, cornerRadius: CGFloat, includeRim: Bool) -> CALayer {
    let tileLayer = CALayer()
    tileLayer.frame = CGRect(x: 0, y: 0, width: tileSize, height: tileSize)
    tileLayer.cornerRadius = cornerRadius
    tileLayer.cornerCurve = .continuous
    tileLayer.masksToBounds = true

    let tilePixels = max(1, Int(round(tileSize)))
    let spaceLayer = CALayer()
    spaceLayer.frame = tileLayer.bounds
    spaceLayer.contents = renderPixelSpaceSky(tilePixels: tilePixels, iconSize: iconSize)
    tileLayer.addSublayer(spaceLayer)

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
    robotLayer.minificationFilter = iconSize >= 128 ? .nearest : .trilinear
    robotLayer.shadowColor = CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 1.0)
    robotLayer.shadowOpacity = 0.52
    robotLayer.shadowOffset = CGSize(width: 0, height: -10.0 * scale)
    robotLayer.shadowRadius = 15.0 * scale
    tileLayer.addSublayer(robotLayer)

    if includeRim {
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
    }

    return tileLayer
}

func renderFullBleedTile(size: Int) -> CGImage {
    let s = CGFloat(size)
    let scale = s / 824.0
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
    rootLayer.addSublayer(makeTileLayer(tileSize: s, iconSize: size, scale: scale, cornerRadius: 0, includeRim: false))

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
    shadowLayer.backgroundColor = CGColor(srgbRed: 0.043, green: 0.067, blue: 0.122, alpha: 1.0)
    shadowLayer.shadowColor = CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 1.0)
    shadowLayer.shadowOpacity = 0.36
    shadowLayer.shadowOffset = CGSize(width: 0, height: -12.0 * scale)
    shadowLayer.shadowRadius = 16.0 * scale
    rootLayer.addSublayer(shadowLayer)

    let tileLayer = makeTileLayer(tileSize: tileSize, iconSize: size, scale: scale, cornerRadius: cornerRadius, includeRim: true)
    tileLayer.frame = CGRect(x: tileMargin, y: tileMargin, width: tileSize, height: tileSize)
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

let tile256 = renderFullBleedTile(size: 256)
savePNG(tile256, to: outTilePngPath)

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

print("Generated \(outMacPngPath), \(outIcnsPath), and \(outTilePngPath)")
