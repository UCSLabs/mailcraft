// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

// MailCraft in the Share menu of macOS (#3374). This only carries: what was shared goes, copied,
// into one file in the extension's own folder, and the MailCraft this is part of opens that file.
// What is in the file, and how it is read as something hostile, is in crates/engine/src/shared.rs.
// Nothing is looked into here, nothing is fetched, and nothing is sent.

import AppKit
import UniformTypeIdentifiers

/// The limits of a message, as MailCraft has them (crates/engine/src/shared.rs, whose tests compare
/// the two): what is over them is left out here, and counted, so that the rest still arrives.
private let mostFiles = 200
private let largestFile: UInt64 = 64 << 20
private let largestShare: UInt64 = 256 << 20
private let longestText = 100_000
private let mostLinks = 20
private let longestLink = 4_096
/// A copy MailCraft didn't take is removed by the next share this long after.
private let keptFor: TimeInterval = 24 * 60 * 60

private enum Failure: LocalizedError {
    case nothing
    // (For the system's log: the Share menu shows no message of an extension's.)
    var errorDescription: String? { "There is nothing here MailCraft can put in a message." }
}

/// What was shared, in the order it was: each thing is brought by the system on a queue of its own.
private final class Gathered: @unchecked Sendable {
    enum Thing {
        case file(URL, name: String)
        case link(String)
        case text(String)
        case leftOut
    }

    private let lock = NSLock()
    private var things: [Int: Thing] = [:]

    func put(_ thing: Thing, at place: Int) {
        lock.lock()
        defer { lock.unlock() }
        things[place] = thing
    }

    var inOrder: [Thing] {
        lock.lock()
        defer { lock.unlock() }
        return things.sorted { $0.key < $1.key }.map(\.value)
    }
}

/// The room a message has left for files. The system brings each file on a queue of its own: it is
/// counted before it is copied, so that what there is no room for is never written.
private final class Room: @unchecked Sendable {
    private let lock = NSLock()
    private var files = 0
    private var size: UInt64 = 0

    func take(_ more: UInt64) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        guard files < mostFiles, more <= largestFile, size + more <= largestShare else { return false }
        files += 1
        size += more
        return true
    }

    /// One that was counted couldn't be copied.
    func giveBack(_ less: UInt64) {
        lock.lock()
        defer { lock.unlock() }
        files -= 1
        size -= less
    }
}

/// Whether MailCraft makes a link of `address` (`is_web_address` in crates/engine/src/shared.rs):
/// one it would drop is counted here as left out.
private func isWebAddress(_ address: String) -> Bool {
    let length = address.utf8.count
    let start = address.prefix(8).lowercased()
    return length <= longestLink && (start.hasPrefix("http://") && length > 7 || start == "https://" && length > 8)
}

@objc(ShareViewController)
final class ShareViewController: NSViewController {
    private var started = false
    private let room = Room()
    /// The copies of what is being shared, removed when it is over.
    private let copies = FileManager.default.temporaryDirectory.appendingPathComponent("copies-" + UUID().uuidString, isDirectory: true)

    override func loadView() {
        let wheel = NSProgressIndicator(frame: NSRect(x: 34, y: 14, width: 32, height: 32))
        wheel.style = .spinning
        wheel.startAnimation(nil)
        view = NSView(frame: NSRect(x: 0, y: 0, width: 100, height: 60))
        view.addSubview(wheel)
    }

    override func viewDidAppear() {
        super.viewDidAppear()
        guard !started, let context = extensionContext else { return }
        started = true
        removeOldShares()
        gather(context.inputItems.compactMap { $0 as? NSExtensionItem }) { [weak self] subject, things in
            guard let self else { return }
            do {
                self.hand(try self.write(subject: subject, things), context)
            } catch {
                try? FileManager.default.removeItem(at: self.copies)
                context.cancelRequest(withError: error)
            }
        }
    }

    // MARK: What was shared

    private func gather(_ items: [NSExtensionItem], then done: @escaping (String, [Gathered.Thing]) -> Void) {
        let gathered = Gathered()
        let group = DispatchGroup()
        var place = 0
        for item in items {
            // (Before the item's files and links, as the text a page or a note is shared with.)
            if let text = item.attributedContentText?.string, !text.isEmpty {
                gathered.put(.text(text), at: place)
                place += 1
            }
            for provider in item.attachments ?? [] {
                take(provider, at: place, gathered, group)
                place += 1
            }
        }
        let title = items.lazy.compactMap { $0.attributedTitle?.string }.first { !$0.isEmpty }
        group.notify(queue: .main) { done(title ?? "", gathered.inOrder) }
    }

    /// One thing: a file by where it is, else a web address, else text, else whatever its program
    /// makes a file of (a picture, say).
    private func take(_ provider: NSItemProvider, at place: Int, _ gathered: Gathered, _ group: DispatchGroup) {
        gathered.put(.leftOut, at: place)
        group.enter()
        if provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
            _ = provider.loadObject(ofClass: URL.self) { url, _ in
                if let url, url.isFileURL, let copy = self.copied(url) { gathered.put(copy, at: place) }
                group.leave()
            }
        } else if provider.hasItemConformingToTypeIdentifier(UTType.url.identifier) {
            _ = provider.loadObject(ofClass: URL.self) { url, _ in
                if let url { gathered.put(.link(url.absoluteString), at: place) }
                group.leave()
            }
        } else if provider.hasItemConformingToTypeIdentifier(UTType.plainText.identifier) {
            _ = provider.loadObject(ofClass: String.self) { text, _ in
                if let text { gathered.put(.text(text), at: place) }
                group.leave()
            }
        } else if let type = provider.registeredTypeIdentifiers.first {
            _ = provider.loadFileRepresentation(forTypeIdentifier: type) { url, _ in
                if let url, let copy = self.copied(url) { gathered.put(copy, at: place) }
                group.leave()
            }
        } else {
            group.leave()
        }
    }

    /// A copy of the file at `url` in the extension's own folder; none of a folder, or of a file
    /// a message has no room for.
    private func copied(_ url: URL) -> Gathered.Thing? {
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        let files = FileManager.default
        guard let kind = try? url.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey]), kind.isRegularFile == true,
              let size = kind.fileSize.map(UInt64.init), room.take(size)
        else { return nil }
        let copy = copies.appendingPathComponent(UUID().uuidString)
        do {
            try files.createDirectory(at: copies, withIntermediateDirectories: true)
            try files.copyItem(at: url, to: copy)
        } catch {
            try? files.removeItem(at: copy)
            room.giveBack(size)
            return nil
        }
        return .file(copy, name: url.lastPathComponent)
    }

    // MARK: The file MailCraft opens

    private struct Head: Encodable {
        struct File: Encodable {
            var name: String
            var size: UInt64
        }

        var subject = ""
        var text = ""
        var links: [String] = []
        var files: [File] = []
        var leftOut = 0
    }

    private func write(subject: String, _ things: [Gathered.Thing]) throws -> URL {
        var head = Head(subject: subject)
        var files: [URL] = []
        var texts: [String] = []
        var total: UInt64 = 0
        for thing in things {
            switch thing {
            case let .file(copy, name):
                // (Its size once more: it may have changed while it was copied.)
                let size = try FileManager.default.attributesOfItem(atPath: copy.path)[.size] as? UInt64 ?? 0
                if files.count < mostFiles, size <= largestFile, total + size <= largestShare {
                    files.append(copy)
                    head.files.append(Head.File(name: name, size: size))
                    total += size
                } else {
                    head.leftOut += 1
                }
            case let .link(address):
                if head.links.count < mostLinks, isWebAddress(address) { head.links.append(address) } else { head.leftOut += 1 }
            case let .text(text): if !texts.contains(text) { texts.append(text) }
            case .leftOut: head.leftOut += 1
            }
        }
        // A page is shared as its address, with its title for the text: that is the subject.
        if head.subject.isEmpty, !head.links.isEmpty, texts.count == 1, let title = texts.first, !title.contains(where: \.isNewline) {
            head.subject = title
            texts = []
        }
        head.text = String(String.UnicodeScalarView(texts.joined(separator: "\n\n").unicodeScalars.prefix(longestText)))
        // (With only things left out, MailCraft still says that they were.)
        if files.isEmpty, head.links.isEmpty, head.text.isEmpty, head.leftOut == 0 { throw Failure.nothing }

        let share = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".mailcraftshare")
        // (Only this user's, from the start.)
        guard FileManager.default.createFile(atPath: share.path, contents: nil, attributes: [.posixPermissions: 0o600]) else {
            throw CocoaError(.fileWriteUnknown)
        }
        do {
            try fill(share, head, files)
        } catch {
            // (A disk that is full, say: half a share is of no use to anybody.)
            try? FileManager.default.removeItem(at: share)
            throw error
        }
        return share
    }

    private func fill(_ share: URL, _ head: Head, _ files: [URL]) throws {
        let out = try FileHandle(forWritingTo: share)
        defer { try? out.close() }
        try out.write(contentsOf: Data("MailCraft share 1\n".utf8))
        // (JSON on one line: a line break in it is written `\n`.)
        try out.write(contentsOf: JSONEncoder().encode(head))
        try out.write(contentsOf: Data("\n".utf8))
        for copy in files {
            let file = try FileHandle(forReadingFrom: copy)
            defer { try? file.close() }
            while let piece = try file.read(upToCount: 1 << 20), !piece.isEmpty {
                try out.write(contentsOf: piece)
            }
        }
    }

    /// Have the MailCraft this is part of open `share`: that one, not another copy of it.
    ///
    /// The share is over as soon as MailCraft has been asked for, not once it has started. When it
    /// wasn't open, its start has macOS register what is in the app again, which ends this extension:
    /// the program the share came from would be told that it failed, although MailCraft has the
    /// files. (Asking for MailCraft only when the share is over is too late: the extension is ended
    /// first, and the share stays where it is.)
    private func hand(_ share: URL, _ context: NSExtensionContext) {
        // MailCraft.app/Contents/PlugIns/MailCraftShare.appex
        let mailcraft = Bundle.main.bundleURL.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let how = NSWorkspace.OpenConfiguration()
        how.activates = true
        NSWorkspace.shared.open([share], withApplicationAt: mailcraft, configuration: how) { _, error in
            if let error { NSLog("MailCraft couldn't be opened: %@", error.localizedDescription) }
        }
        try? FileManager.default.removeItem(at: copies)
        context.completeRequest(returningItems: nil)
    }

    /// MailCraft removes a share once it has read it; one it never got to doesn't stay for good.
    private func removeOldShares() {
        let files = FileManager.default
        let old = Date(timeIntervalSinceNow: -keptFor)
        let left = try? files.contentsOfDirectory(at: files.temporaryDirectory, includingPropertiesForKeys: [.contentModificationDateKey])
        for file in left ?? [] {
            if let made = try? file.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate, made < old {
                try? files.removeItem(at: file)
            }
        }
    }
}
