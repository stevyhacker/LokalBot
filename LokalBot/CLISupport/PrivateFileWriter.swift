import Darwin
import Foundation

enum PrivateFileWriter {
    static func ensurePrivateDirectory(at url: URL) throws {
        let parent = url.deletingLastPathComponent()
        try FileManager.default.createDirectory(at: parent, withIntermediateDirectories: true)
        if mkdir(url.path, 0o700) != 0 {
            let code = errno
            if code != EEXIST {
                throw POSIXError(POSIXErrorCode(rawValue: code) ?? .EIO)
            }
            var info = stat()
            guard lstat(url.path, &info) == 0,
                  (info.st_mode & S_IFMT) == S_IFDIR else {
                throw POSIXError(.ENOTDIR)
            }
        }
        if chmod(url.path, 0o700) != 0 {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EPERM)
        }
    }

    static func ensurePrivateRootDirectory(at url: URL) throws {
        try ensurePrivateDirectory(at: url.resolvingSymlinksInPath())
    }

    static func writeAtomically(
        _ data: Data,
        to url: URL,
        ensurePrivateParent: Bool = false
    ) throws {
        let directory = url.deletingLastPathComponent()
        if ensurePrivateParent {
            try ensurePrivateDirectory(at: directory)
        } else {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        }
        let tempURL = directory.appendingPathComponent(
            ".\(url.lastPathComponent).\(UUID().uuidString).tmp")
        let descriptor = open(
            tempURL.path,
            O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC | O_NOFOLLOW,
            0o600)
        guard descriptor >= 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
        var closed = false
        func cleanup() {
            if !closed {
                close(descriptor)
                closed = true
            }
            _ = unlink(tempURL.path)
        }
        do {
            if fchmod(descriptor, 0o600) != 0 {
                throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EPERM)
            }
            try writeAll(data, to: descriptor)
            if fcntl(descriptor, F_FULLFSYNC) != 0 && fsync(descriptor) != 0 {
                throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
            }
            if close(descriptor) != 0 {
                closed = true
                throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
            }
            closed = true
            if rename(tempURL.path, url.path) != 0 {
                throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
            }
        } catch {
            cleanup()
            throw error
        }
    }

    private static func writeAll(_ data: Data, to descriptor: Int32) throws {
        try data.withUnsafeBytes { rawBuffer in
            guard let baseAddress = rawBuffer.baseAddress else { return }
            var remaining = rawBuffer.count
            var offset = 0
            while remaining > 0 {
                let written = Darwin.write(descriptor, baseAddress.advanced(by: offset), remaining)
                if written < 0 {
                    if errno == EINTR { continue }
                    throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
                }
                if written == 0 {
                    throw POSIXError(.EIO)
                }
                offset += written
                remaining -= written
            }
        }
    }
}
