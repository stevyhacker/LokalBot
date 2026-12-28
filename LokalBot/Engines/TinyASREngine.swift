import Darwin
import Foundation
import LokalBotTinyAsrFFI

enum TinyASRCatalog {
    struct PinnedFile: Sendable, Equatable {
        let name: String
        let bytes: Int64
        let sha256: String
    }

    struct Pack: Sendable, Equatable {
        let id: String
        let displayName: String
        let file: PinnedFile
        let lidCandidates: [String]
    }

    struct Route: Sendable, Equatable {
        let pack: Pack
        let languageTag: String
    }

    static let repository = "TelegramMessenger/TinyASR"
    static let revision = "7a22af6ecb5b28aab96afb92be6b528b079a4d7d"
    static let defaultPackID = "en-ru-uk"

    static let sileroVad = PinnedFile(
        name: "models/silero_vad.onnx.gz",
        bytes: 1_936_861,
        sha256: "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13")

    static let tinylid = PinnedFile(
        name: "models/tinylid.bin.gz",
        bytes: 3_877_996,
        sha256: "40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876")

    static let packs: [Pack] = [
        Pack(
            id: "en-ru-uk",
            displayName: "TinyASR English / Russian / Ukrainian",
            file: PinnedFile(
                name: "models/en-ru-uk.tzf.gz",
                bytes: 33_400_935,
                sha256: "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53"),
            lidCandidates: ["en", "ru", "uk"]),
        Pack(
            id: "bg-sr-hr-bs-sl-mk",
            displayName: "TinyASR South Slavic",
            file: PinnedFile(
                name: "models/bg-sr-hr-bs-sl-mk.tzf.gz",
                bytes: 36_792_910,
                sha256: "5a0818f88129b4ca15a6e5684901329a056661d9b8b8025d69ac8bb242d9d189"),
            lidCandidates: ["bg", "sr_latn", "hr", "bs", "sl", "mk"]),
        Pack(
            id: "fr-de",
            displayName: "TinyASR French / German",
            file: PinnedFile(
                name: "models/fr-de.tzf.gz",
                bytes: 32_274_593,
                sha256: "bad824503ae2250abab9004e36e863746e540209e01200a2294314e185a6b226"),
            lidCandidates: ["fr", "de"]),
        Pack(
            id: "en-es-it-pt",
            displayName: "TinyASR Spanish / Italian / Portuguese",
            file: PinnedFile(
                name: "models/en-es-it-pt.tzf.gz",
                bytes: 32_201_841,
                sha256: "7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20"),
            lidCandidates: ["es", "it", "pt"]),
        Pack(
            id: "nl-sv-no-da-is-af",
            displayName: "TinyASR Dutch / Nordic / Afrikaans",
            file: PinnedFile(
                name: "models/nl-sv-no-da-is-af.tzf.gz",
                bytes: 38_278_216,
                sha256: "f3953e13b986071c11fc333ae6d9ca973fc0a67e9364fb5203e4ac7082e8d234"),
            lidCandidates: ["nl", "sv", "no-Bokmål", "da", "is", "af"]),
        Pack(
            id: "pl-cs-sk",
            displayName: "TinyASR Polish / Czech / Slovak",
            file: PinnedFile(
                name: "models/pl-cs-sk.tzf.gz",
                bytes: 31_813_763,
                sha256: "66ecf9a7b787e9dc77e8b1eb56357e38f309101ea8c531825b34961f8da891fd"),
            lidCandidates: ["pl", "cs", "sk"]),
        Pack(
            id: "tr-az",
            displayName: "TinyASR Turkish / Azerbaijani",
            file: PinnedFile(
                name: "models/tr-az.tzf.gz",
                bytes: 31_313_496,
                sha256: "8c24de3262e4615cb0734a32be7ebf9e48eaddf60d9a9bfd4f95d16bb0691a78"),
            lidCandidates: ["tr", "az"]),
        Pack(
            id: "zh",
            displayName: "TinyASR Chinese (Mandarin)",
            file: PinnedFile(
                name: "models/zh.tzf.gz",
                bytes: 37_248_428,
                sha256: "533cd1ccf30fc6f4e0308dfa81f80f0323bacc51a927c1850a24e7a8e176bb59"),
            lidCandidates: ["zh-Hans"]),
        Pack(
            id: "yue",
            displayName: "TinyASR Chinese (Cantonese)",
            file: PinnedFile(
                name: "models/yue.tzf.gz",
                bytes: 39_728_127,
                sha256: "8e7cce5aed5c546930259bb7f0eb5073b72194c2a403775b5b30e00c32fec29e"),
            lidCandidates: ["yue"]),
        Pack(
            id: "ja",
            displayName: "TinyASR Japanese",
            file: PinnedFile(
                name: "models/ja.tzf.gz",
                bytes: 38_764_152,
                sha256: "a45ae9ceefd835f445129186d305162ee40a2c7603b2c8bd762e4a51cbb303d7"),
            lidCandidates: ["ja"]),
        Pack(
            id: "ko",
            displayName: "TinyASR Korean",
            file: PinnedFile(
                name: "models/ko.tzf.gz",
                bytes: 37_771_646,
                sha256: "90628502ceb88b0d06f7d47a0d01f2a2c5be7ff5df940050c8a58837396a24f0"),
            lidCandidates: ["ko"]),
        Pack(
            id: "ar",
            displayName: "TinyASR Arabic",
            file: PinnedFile(
                name: "models/ar.tzf.gz",
                bytes: 31_288_180,
                sha256: "ab77dcb6a17fd2b4b0d0ecf1534f6b1147ab28dbabcd6e5a4c4340bdd5eeb4e3"),
            lidCandidates: ["ar"]),
        Pack(
            id: "hi-mr-ur",
            displayName: "TinyASR Hindi / Marathi / Urdu",
            file: PinnedFile(
                name: "models/hi-mr-ur.tzf.gz",
                bytes: 31_845_582,
                sha256: "e3e961db0dfb0fc7508b70015280a1e7aae97d5a458840ca08b7d475e59a94ed"),
            lidCandidates: ["hi", "mr", "ur"]),
        Pack(
            id: "th-lo",
            displayName: "TinyASR Thai / Lao",
            file: PinnedFile(
                name: "models/th-lo.tzf.gz",
                bytes: 36_804_870,
                sha256: "0293cfe94a3a344c308365e348570427d6436f7bcc737da961d69eedc4c2b7d8"),
            lidCandidates: ["th", "lo"]),
        Pack(
            id: "vi",
            displayName: "TinyASR Vietnamese",
            file: PinnedFile(
                name: "models/vi.tzf.gz",
                bytes: 36_794_068,
                sha256: "57435cb0ccc03aabd571b15fe550dcb5474f7abc75d4e7f541aaa7d5cf6d25fe"),
            lidCandidates: ["vi"]),
        Pack(
            id: "id-ms",
            displayName: "TinyASR Indonesian / Malay",
            file: PinnedFile(
                name: "models/id-ms.tzf.gz",
                bytes: 31_307_736,
                sha256: "5f4dc3a9a59b4ffbac3dfcef3cbd487c1859cb3967f38c1400e7a85230ae7eac"),
            lidCandidates: ["id", "ms"]),
        Pack(
            id: "fa",
            displayName: "TinyASR Persian",
            file: PinnedFile(
                name: "models/fa.tzf.gz",
                bytes: 35_815_690,
                sha256: "88dce8f9af55e337f325834222808017fe5764a35e5a8ac52375b4779808e71f"),
            lidCandidates: ["fa"]),
        Pack(
            id: "he",
            displayName: "TinyASR Hebrew",
            file: PinnedFile(
                name: "models/he.tzf.gz",
                bytes: 37_799_563,
                sha256: "dcda824d137c690816796803af6dfccaab82beb3a1d9387e446803b12aa2d365"),
            lidCandidates: ["he"]),
        Pack(
            id: "el",
            displayName: "TinyASR Greek",
            file: PinnedFile(
                name: "models/el.tzf.gz",
                bytes: 35_845_004,
                sha256: "d3f8672c1908d2bcc34c92ee33b32ea89deea0c0e94559b923d5b4a7f3cc2361"),
            lidCandidates: ["el"]),
        Pack(
            id: "hu-fi-et",
            displayName: "TinyASR Hungarian / Finnish / Estonian",
            file: PinnedFile(
                name: "models/hu-fi-et.tzf.gz",
                bytes: 37_774_766,
                sha256: "1a9748a89206e1dd0d34111d36e9c26e6ce81118da9258287601adcaaebca353"),
            lidCandidates: ["hu", "fi", "et"]),
        Pack(
            id: "ro-sq",
            displayName: "TinyASR Romanian / Albanian",
            file: PinnedFile(
                name: "models/ro-sq.tzf.gz",
                bytes: 36_809_390,
                sha256: "3ded1e7a2330cf38ebabbf1521d90f91ab6f3c32fbf01be009910fc190546d91"),
            lidCandidates: ["ro", "sq"]),
        Pack(
            id: "lt-lv",
            displayName: "TinyASR Lithuanian / Latvian",
            file: PinnedFile(
                name: "models/lt-lv.tzf.gz",
                bytes: 36_807_639,
                sha256: "908d833e27a77289c20ff114b9567e45836d33eb7b79af037df649906b7d6991"),
            lidCandidates: ["lt", "lv"]),
        Pack(
            id: "ka-hy",
            displayName: "TinyASR Georgian / Armenian",
            file: PinnedFile(
                name: "models/ka-hy.tzf.gz",
                bytes: 36_813_389,
                sha256: "28977ea8f4dae34968e1bc8f717dc8c34773fdbad97e5991c4fa369e22e5d73b"),
            lidCandidates: ["ka", "hy"]),
        Pack(
            id: "kk-ky",
            displayName: "TinyASR Kazakh / Kyrgyz",
            file: PinnedFile(
                name: "models/kk-ky.tzf.gz",
                bytes: 37_766_858,
                sha256: "9af0bc3bb49824d7c5e02a9f81118b19d5d8984af75479a8ab18e8e0ccc7bd12"),
            lidCandidates: ["kk", "ky"]),
        Pack(
            id: "uz",
            displayName: "TinyASR Uzbek",
            file: PinnedFile(
                name: "models/uz.tzf.gz",
                bytes: 34_192_838,
                sha256: "28593eb4d94907077162a508c3953913e25ee1ae7e1c49888812e86e4a955546"),
            lidCandidates: ["uz-Latn"]),
        Pack(
            id: "tg",
            displayName: "TinyASR Tajik",
            file: PinnedFile(
                name: "models/tg.tzf.gz",
                bytes: 36_742_394,
                sha256: "362f72d70df36b7c7dfeb78b440165d2c3035468dcb39eed0997aa371ebe2f69"),
            lidCandidates: ["tg"]),
        Pack(
            id: "tk",
            displayName: "TinyASR Turkmen",
            file: PinnedFile(
                name: "models/tk.tzf.gz",
                bytes: 36_778_359,
                sha256: "17c8a03f92f6a80f3d20536fea81b685b8fe801f7b2226c767cf0f27fb27c967"),
            lidCandidates: ["tk"]),
        Pack(
            id: "tt-ba",
            displayName: "TinyASR Tatar / Bashkir",
            file: PinnedFile(
                name: "models/tt-ba.tzf.gz",
                bytes: 37_754_681,
                sha256: "3417ec872ce7cd9fff0935534a01d788d05b66d5c3e1b6c84f2b46d020442052"),
            lidCandidates: ["tt", "ba"]),
        Pack(
            id: "mn",
            displayName: "TinyASR Mongolian",
            file: PinnedFile(
                name: "models/mn.tzf.gz",
                bytes: 36_715_471,
                sha256: "4ad0c074a4996f2e7de27a96504b5967fb53dc218b1c701c7c7b34d87f50f295"),
            lidCandidates: ["mn"]),
        Pack(
            id: "my",
            displayName: "TinyASR Burmese",
            file: PinnedFile(
                name: "models/my.tzf.gz",
                bytes: 35_838_550,
                sha256: "d0deec7b8c745e5f66424c3b98e745d300b0c5f881372a040216dfcbdffda7ce"),
            lidCandidates: ["my"]),
        Pack(
            id: "en-km",
            displayName: "TinyASR Khmer",
            file: PinnedFile(
                name: "models/en-km.tzf.gz",
                bytes: 30_127_841,
                sha256: "3c967ecf85208ef859f8610084df306b844f01a82f072aeda1413f960774d590"),
            lidCandidates: ["km"]),
        Pack(
            id: "am",
            displayName: "TinyASR Amharic",
            file: PinnedFile(
                name: "models/am.tzf.gz",
                bytes: 36_730_123,
                sha256: "51a75b6df8bdc1b1d220015c5a9849499dfe63b8e1c59b7e9d4fa5777f6bb827"),
            lidCandidates: ["am"]),
        Pack(
            id: "be",
            displayName: "TinyASR Belarusian",
            file: PinnedFile(
                name: "models/be.tzf.gz",
                bytes: 36_771_925,
                sha256: "550c75a2e67f7d9a8f9a294a30d174ea3d4e6823035ce7905581f034c406f744"),
            lidCandidates: ["be"]),
        Pack(
            id: "bn",
            displayName: "TinyASR Bengali",
            file: PinnedFile(
                name: "models/bn.tzf.gz",
                bytes: 35_834_382,
                sha256: "acf676cdf33b97072f83224a5af7af105f1a4d86d7e448b6a4afc5d387cba791"),
            lidCandidates: ["bn"]),
        Pack(
            id: "gu-bn-pa-si-or-as",
            displayName: "TinyASR Gujarati / Punjabi / Sinhala / Odia / Assamese",
            file: PinnedFile(
                name: "models/gu-bn-pa-si-or-as.tzf.gz",
                bytes: 38_290_793,
                sha256: "5199fb8981ed019731d7baa1b078043607814b9c10ee76f0ef741a4583d9c83d"),
            lidCandidates: ["gu", "pa", "si", "or", "as"]),
        Pack(
            id: "ta-te-kn-ml",
            displayName: "TinyASR Tamil / Telugu / Kannada / Malayalam",
            file: PinnedFile(
                name: "models/ta-te-kn-ml.tzf.gz",
                bytes: 38_749_394,
                sha256: "650a602c38c3472f0edc7aed79419fa059dc1b8887dc2e49e2333503add04853"),
            lidCandidates: ["ta", "te", "kn", "ml"]),
        Pack(
            id: "ku",
            displayName: "TinyASR Kurdish",
            file: PinnedFile(
                name: "models/ku.tzf.gz",
                bytes: 36_787_158,
                sha256: "142e1985f19571e75761fecd7d40d27d67f6c21090e4245cdebbb28205b08ae8"),
            lidCandidates: ["ku-Kurmanji"]),
    ]

    static var defaultPack: Pack { packs[0] }

    static var baseFiles: [PinnedFile] {
        [sileroVad, tinylid, defaultPack.file]
    }

    static var baseDownloadBytes: Int64 {
        baseFiles.reduce(Int64(0)) { $0 + $1.bytes }
    }

    static func pack(id: String) -> Pack? {
        packs.first { $0.id == id }
    }

    static func downloadURL(for file: PinnedFile) -> URL {
        URL(string: "https://huggingface.co/\(repository)/resolve/\(revision)/\(file.name)")!
    }

    static func unpackedPath(for file: PinnedFile) -> String {
        file.name.hasSuffix(".gz") ? String(file.name.dropLast(3)) : file.name
    }

    static func route(languageCode: String?) -> Route? {
        guard let raw = languageCode else { return nil }
        let normalized = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
            .replacingOccurrences(of: "_", with: "-")
        guard !normalized.isEmpty, normalized != "auto" else { return nil }
        let mapping: (String, String)? = switch normalized {
        case "en": ("en-ru-uk", "en")
        case "ru": ("en-ru-uk", "ru")
        case "uk": ("en-ru-uk", "uk")
        case "bg": ("bg-sr-hr-bs-sl-mk", "bg")
        case "sr", "sr-latn": ("bg-sr-hr-bs-sl-mk", "sr_latn")
        case "sr-cyrl": ("bg-sr-hr-bs-sl-mk", "sr")
        case "hr": ("bg-sr-hr-bs-sl-mk", "hr")
        case "bs", "cnr", "bcms": ("bg-sr-hr-bs-sl-mk", "bs")
        case "sl": ("bg-sr-hr-bs-sl-mk", "sl")
        case "mk": ("bg-sr-hr-bs-sl-mk", "mk")
        case "fr": ("fr-de", "fr")
        case "de": ("fr-de", "de")
        case "es": ("en-es-it-pt", "es")
        case "it": ("en-es-it-pt", "it")
        case "pt", "pt-pt", "pt-br": ("en-es-it-pt", "pt")
        case "nl": ("nl-sv-no-da-is-af", "nl")
        case "sv": ("nl-sv-no-da-is-af", "sv")
        case "no", "nb", "no-bokmal", "no-bokmål": ("nl-sv-no-da-is-af", "no-Bokmål")
        case "nn", "no-nynorsk": ("nl-sv-no-da-is-af", "no-Nynorsk")
        case "da": ("nl-sv-no-da-is-af", "da")
        case "is": ("nl-sv-no-da-is-af", "is")
        case "af": ("nl-sv-no-da-is-af", "af")
        case "pl": ("pl-cs-sk", "pl")
        case "cs": ("pl-cs-sk", "cs")
        case "sk": ("pl-cs-sk", "sk")
        case "tr": ("tr-az", "tr")
        case "az": ("tr-az", "az")
        case "zh", "zh-hans": ("zh", "zh-Hans")
        case "zh-hant": ("zh", "zh-Hant")
        case "yue": ("yue", "yue")
        case "ja": ("ja", "ja")
        case "ja-hira": ("ja", "ja-Hira")
        case "ja-kana": ("ja", "ja-Kana")
        case "ko": ("ko", "ko")
        case "ar": ("ar", "ar")
        case "ar-eg": ("ar", "ar-EG")
        case "hi": ("hi-mr-ur", "hi")
        case "hi-deva": ("hi-mr-ur", "hi-Deva")
        case "mr": ("hi-mr-ur", "mr")
        case "mr-deva": ("hi-mr-ur", "mr-Deva")
        case "ur": ("hi-mr-ur", "ur")
        case "th": ("th-lo", "th")
        case "lo": ("th-lo", "lo")
        case "vi": ("vi", "vi")
        case "id": ("id-ms", "id")
        case "ms": ("id-ms", "ms")
        case "fa": ("fa", "fa")
        case "he", "iw": ("he", "he")
        case "el": ("el", "el")
        case "hu": ("hu-fi-et", "hu")
        case "fi": ("hu-fi-et", "fi")
        case "et": ("hu-fi-et", "et")
        case "ro": ("ro-sq", "ro")
        case "sq": ("ro-sq", "sq")
        case "lt": ("lt-lv", "lt")
        case "lv": ("lt-lv", "lv")
        case "ka": ("ka-hy", "ka")
        case "hy": ("ka-hy", "hy")
        case "kk": ("kk-ky", "kk")
        case "ky": ("kk-ky", "ky")
        case "uz", "uz-latn": ("uz", "uz-Latn")
        case "uz-cyrl": ("uz", "uz-Cyrl")
        case "tg": ("tg", "tg")
        case "tk": ("tk", "tk")
        case "tt": ("tt-ba", "tt")
        case "ba": ("tt-ba", "ba")
        case "mn": ("mn", "mn")
        case "my": ("my", "my")
        case "km": ("en-km", "km")
        case "am": ("am", "am")
        case "be": ("be", "be")
        case "bn": ("bn", "bn")
        case "gu": ("gu-bn-pa-si-or-as", "gu")
        case "pa": ("gu-bn-pa-si-or-as", "pa")
        case "si": ("gu-bn-pa-si-or-as", "si")
        case "or": ("gu-bn-pa-si-or-as", "or")
        case "as": ("gu-bn-pa-si-or-as", "as")
        case "ta": ("ta-te-kn-ml", "ta")
        case "te": ("ta-te-kn-ml", "te")
        case "kn": ("ta-te-kn-ml", "kn")
        case "ml": ("ta-te-kn-ml", "ml")
        case "ku", "kmr", "ku-kurmanji": ("ku", "ku-Kurmanji")
        case "ckb", "ku-sorani": ("ku", "ku-Sorani")
        default: nil
        }
        if let (packID, tag) = mapping, let pack = pack(id: packID) {
            return Route(pack: pack, languageTag: tag)
        }
        if let dash = normalized.firstIndex(of: "-") {
            return route(languageCode: String(normalized[..<dash]))
        }
        return nil
    }

    static func requiredFiles(for languageCode: String?) -> [PinnedFile] {
        var files = baseFiles
        if let route = route(languageCode: languageCode),
           route.pack.id != defaultPackID {
            files.append(route.pack.file)
        }
        return files
    }
}

enum TinyASRError: LocalizedError, Equatable, Sendable {
    case unsupportedLanguage(String)
    case runtimeError(String)
    case missingModelFiles(String)

    var errorDescription: String? {
        switch self {
        case .unsupportedLanguage(let code):
            "TinyASR does not support language \"\(code)\"."
        case .runtimeError(let message):
            "TinyASR failed: \(message)"
        case .missingModelFiles(let name):
            "\(name) is not downloaded yet. Download TinyASR in Settings → Models."
        }
    }
}

actor TinyASREngine: TranscriptionEngine {
    static let shared = TinyASREngine()

    nonisolated let displayName = "TinyASR (ultra-light CPU)"
    nonisolated let checkpointIdentity = "tinyasr-v10"
    nonisolated let supportsStreaming = false
    nonisolated let speakerAttribution: SpeakerAttributionStrategy = .alignedWords
    nonisolated let providesWordTimings = true

    private static let runtimeID = "transcription:tinyasr"
    private static let estimatedRuntimeBytes: UInt64 = 160 * 1_048_576
    private static let defaultThreads: Int32 = 4
    private static let defaultBeamWidth: Int32 = 4
    private static let maxWindowSeconds: TimeInterval = 30.0
    private static let maxWindowGapSeconds: TimeInterval = 5.0
    private static let maxLidProbeSamples = 30 * 16_000

    private final class NativeModelHandle: @unchecked Sendable {
        let raw: OpaquePointer

        init(_ raw: OpaquePointer) {
            self.raw = raw
        }

        deinit {
            lb_tinyasr_model_free(raw)
        }
    }

    private final class NativeLidHandle: @unchecked Sendable {
        let raw: OpaquePointer

        init(_ raw: OpaquePointer) {
            self.raw = raw
        }

        deinit {
            lb_tinyasr_lid_free(raw)
        }
    }

    private let appSupport: URL
    private let downloadSession: URLSession
    private var loadedModels: [String: NativeModelHandle] = [:]
    private var loadedLid: NativeLidHandle?
    private var lifecycleGeneration: UInt64 = 0
    private let preparation = AsyncSingleFlight()
    private var activeUses = 0
    private lazy var idle = IdleTimer(seconds: 120) { [weak self] in await self?.unload() }

    init(
        appSupport: URL = AppDirectories.applicationSupport,
        downloadSession: URLSession = DownloadURLSession.shared
    ) {
        self.appSupport = appSupport
        self.downloadSession = downloadSession
    }

    nonisolated static func modelsRoot(appSupport: URL = AppDirectories.applicationSupport) -> URL {
        appSupport.appendingPathComponent("tinyasr", isDirectory: true)
    }

    nonisolated static func runtimeVersion() -> Int {
        Int(lb_tinyasr_version())
    }

    nonisolated static func configured(language: String?) -> any TranscriptionEngine {
        ConfiguredTinyASREngine(language: language)
    }

    struct Receipt: Codable, Equatable {
        struct Entry: Codable, Equatable {
            let sourceSHA256: String
            let bytes: Int
        }
        var files: [String: Entry]
    }

    private nonisolated static func receiptURL(in root: URL) -> URL {
        root.appendingPathComponent(".lokalbot-tinyasr.json")
    }

    private nonisolated static func loadReceipt(in root: URL) -> Receipt {
        guard let data = try? Data(contentsOf: receiptURL(in: root)),
              let receipt = try? JSONDecoder().decode(Receipt.self, from: data) else {
            return Receipt(files: [:])
        }
        return receipt
    }

    private nonisolated static func saveReceipt(_ receipt: Receipt, in root: URL) throws {
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        let data = try JSONEncoder().encode(receipt)
        try data.write(to: receiptURL(in: root), options: .atomic)
    }

    nonisolated static func unpackedURL(for file: TinyASRCatalog.PinnedFile, in root: URL) -> URL {
        root.appendingPathComponent(TinyASRCatalog.unpackedPath(for: file))
    }

    nonisolated static func isFileInstalled(
        _ file: TinyASRCatalog.PinnedFile,
        in root: URL,
        receipt: Receipt? = nil
    ) -> Bool {
        let receipt = receipt ?? loadReceipt(in: root)
        let key = TinyASRCatalog.unpackedPath(for: file)
        guard let entry = receipt.files[key],
              entry.sourceSHA256 == file.sha256,
              entry.bytes > 0 else {
            return false
        }
        let url = root.appendingPathComponent(key)
        guard let values = try? url.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey]) else {
            return false
        }
        return values.isRegularFile == true
            && values.isSymbolicLink != true
            && values.fileSize == entry.bytes
    }

    nonisolated static func isDownloaded(
        language: String? = nil,
        appSupport: URL = AppDirectories.applicationSupport
    ) -> Bool {
        let root = modelsRoot(appSupport: appSupport)
        let receipt = loadReceipt(in: root)
        return TinyASRCatalog.requiredFiles(for: language).allSatisfy {
            isFileInstalled($0, in: root, receipt: receipt)
        }
    }

    nonisolated static func installedPacks(
        appSupport: URL = AppDirectories.applicationSupport
    ) -> [TinyASRCatalog.Pack] {
        let root = modelsRoot(appSupport: appSupport)
        let receipt = loadReceipt(in: root)
        return TinyASRCatalog.packs.filter { isFileInstalled($0.file, in: root, receipt: receipt) }
    }

    nonisolated static func markInstalledForTesting(
        files: [TinyASRCatalog.PinnedFile],
        in appSupport: URL
    ) throws {
        let root = modelsRoot(appSupport: appSupport)
        var receipt = loadReceipt(in: root)
        for file in files {
            let destination = unpackedURL(for: file, in: root)
            try FileManager.default.createDirectory(
                at: destination.deletingLastPathComponent(),
                withIntermediateDirectories: true)
            let payload = Data("synthetic-tinyasr".utf8)
            try payload.write(to: destination, options: .atomic)
            receipt.files[TinyASRCatalog.unpackedPath(for: file)] = .init(
                sourceSHA256: file.sha256,
                bytes: payload.count)
        }
        try saveReceipt(receipt, in: root)
    }

    func prepare(progress: ModelPreparationProgressHandler? = nil) async throws {
        try await prepare(language: nil, progress: progress)
    }

    func prepare(language: String?, progress: ModelPreparationProgressHandler? = nil) async throws {
        try Task.checkCancellation()
        try TranscriptionModelChoice.tinyASR.validateLanguage(language)
        if let code = language?.trimmingCharacters(in: .whitespacesAndNewlines),
           !code.isEmpty,
           code.lowercased() != "auto",
           TinyASRCatalog.route(languageCode: code) == nil {
            throw TinyASRError.unsupportedLanguage(code)
        }
        let required = TinyASRCatalog.requiredFiles(for: language)
        let root = Self.modelsRoot(appSupport: appSupport)
        if required.allSatisfy({ Self.isFileInstalled($0, in: root) }) {
            Self.report(.init(fractionCompleted: 1, status: "Ready"), to: progress)
            return
        }
        Self.report(.init(fractionCompleted: nil, status: "Checking..."), to: progress)
        while !required.allSatisfy({ Self.isFileInstalled($0, in: root) }) {
            try Task.checkCancellation()
            try await preparation.run { [weak self] in
                guard let self else { throw CancellationError() }
                try await self.installMissing(files: required, progress: progress)
            }
        }
        Self.report(.init(fractionCompleted: 1, status: "Ready"), to: progress)
    }

    func shutdown() async {
        lifecycleGeneration &+= 1
        loadedModels.removeAll()
        loadedLid = nil
        await ModelRuntimeRegistry.shared.unregister(id: Self.runtimeID)
    }

    private func unload() async {
        guard activeUses == 0, !(await preparation.isRunning) else { return }
        await shutdown()
    }

    private func finishUse() {
        activeUses -= 1
        guard activeUses == 0 else { return }
        Task { await idle.bump() }
    }

    func transcribe(audio url: URL, language: String?) async throws -> Transcript {
        try await transcribe(audio: url, language: language, prompt: nil)
    }

    func transcribe(audio url: URL, language: String?, prompt: String?) async throws -> Transcript {
        try await transcribeForWordAttribution(audio: url, language: language, prompt: prompt).transcript
    }

    func transcribeForWordAttribution(
        audio url: URL,
        language: String?,
        prompt: String?
    ) async throws -> WordTimedTranscript {
        try Task.checkCancellation()
        try TranscriptionModelChoice.tinyASR.validateLanguage(language)
        activeUses += 1
        defer { finishUse() }

        try await prepare(language: language)
        try Task.checkCancellation()

        let rawSpans = try await SpeechActivity.shared.spans(in: url, maxSegmentSeconds: Self.maxWindowSeconds)
        let spans = Self.mergedSpans(
            rawSpans,
            maxGap: Self.maxWindowGapSeconds,
            maxLength: Self.maxWindowSeconds)
        let reader = try SpanAudioReader(url: url)
        guard !spans.isEmpty else {
            return WordTimedTranscript(
                segments: [],
                engine: "tinyasr",
                trackLanguage: nil,
                allowsForcedAlignment: false)
        }

        let resolvedRoute = try await resolveRoute(
            requestedLanguage: language,
            reader: reader,
            spans: spans)
        let modelPtr = try await ensureModelLoaded(pack: resolvedRoute.pack)
        let phrases = AppleSpeechVocabulary.contextualStrings(from: prompt)
        let phrasesJSON: String? = phrases.isEmpty
            ? nil
            : String(data: try JSONEncoder().encode(phrases), encoding: .utf8)

        var utterances: [AppleSpeechEngine.RawUtterance] = []
        for span in spans {
            try Task.checkCancellation()
            let samples = try reader.samples(from: span.start, to: span.end)
            guard !samples.isEmpty else { continue }
            let decoded = try await Self.runTranscribe(
                model: modelPtr,
                samples: samples,
                languageTag: resolvedRoute.languageTag,
                phrasesJSON: phrasesJSON,
                beamWidth: Self.defaultBeamWidth)
            let normalizedText = Transcript.normalizedText(decoded.text)
            guard !normalizedText.isEmpty else { continue }
            let words = Self.convertWords(decoded.words, offset: span.start, ceiling: span.end)
            utterances.append(AppleSpeechEngine.RawUtterance(
                start: span.start,
                end: span.end,
                text: normalizedText,
                words: words))
        }

        var segments = AppleSpeechEngine.buildTimedSegments(from: utterances)
        if let echo = TranscriptionPromptEcho(prompt: prompt) {
            segments = segments.filter { !echo.matches($0.segment.displayText) }
        }
        return WordTimedTranscript(
            segments: segments,
            engine: "tinyasr (\(resolvedRoute.pack.id):\(resolvedRoute.languageTag))",
            trackLanguage: resolvedRoute.languageTag,
            allowsForcedAlignment: false)
    }

    private func installMissing(
        files: [TinyASRCatalog.PinnedFile],
        progress: ModelPreparationProgressHandler?
    ) async throws {
        let root = Self.modelsRoot(appSupport: appSupport)
        let missing = files.filter { !Self.isFileInstalled($0, in: root) }
        guard !missing.isEmpty else { return }

        if UITestRuntime.isUnitTesting {
            try UITestRuntime.refuseDownloadInUnitTests(of: displayName)
        }

        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        let totalBytes = Double(missing.reduce(Int64(0)) { $0 + $1.bytes })
        var completedBytes: Double = 0

        for file in missing {
            try Task.checkCancellation()
            let baseProgress = completedBytes
            let stashed = try await ModelDownloadRouting.download(
                from: TinyASRCatalog.downloadURL(for: file),
                session: downloadSession,
                expectedSHA256: file.sha256,
                expectedBytes: file.bytes
            ) { update in
                let fraction = totalBytes > 0
                    ? min(0.99, (baseProgress + Double(file.bytes) * update.fractionCompleted) / totalBytes)
                    : nil
                Self.report(.init(fractionCompleted: fraction, status: "Downloading..."), to: progress)
            }
            defer { DownloadFileRescuer.cleanup(stashed) }
            try await DownloadIntegrity.verifyDownloaded(
                at: stashed,
                expectedBytes: file.bytes,
                expectedSHA256: file.sha256)
            Self.report(
                .init(
                    fractionCompleted: totalBytes > 0 ? min(0.99, (baseProgress + Double(file.bytes)) / totalBytes) : nil,
                    status: "Unpacking..."),
                to: progress)
            let destination = Self.unpackedURL(for: file, in: root)
            try await Self.gunzipAndRecord(stashed: stashed, file: file, destination: destination, root: root)
            DownloadIntegrity.removeFileAndMarker(at: stashed)
            completedBytes += Double(file.bytes)
        }
        if let stillMissing = files.first(where: { !Self.isFileInstalled($0, in: root) }) {
            throw TinyASRError.missingModelFiles(stillMissing.name)
        }
    }

    private nonisolated static func gunzipAndRecord(
        stashed: URL,
        file: TinyASRCatalog.PinnedFile,
        destination: URL,
        root: URL
    ) async throws {
        try await Task.detached(priority: .utility) {
            try FileManager.default.createDirectory(
                at: destination.deletingLastPathComponent(),
                withIntermediateDirectories: true)
            let lockPath = root.appendingPathComponent(".install-lock").path
            let lockFd = open(lockPath, O_CREAT | O_RDWR | O_CLOEXEC | O_NOFOLLOW, 0o600)
            guard lockFd >= 0 else {
                throw TinyASRError.runtimeError("could not lock TinyASR folder")
            }
            defer { close(lockFd) }
            guard flock(lockFd, LOCK_EX) == 0 else {
                throw TinyASRError.runtimeError("could not acquire TinyASR folder lock")
            }
            defer { flock(lockFd, LOCK_UN) }

            var errorPtr: UnsafeMutablePointer<CChar>?
            let rc = lb_tinyasr_gunzip_file(stashed.path, destination.path, &errorPtr)
            if rc != 0 {
                let message = Self.takeCString(errorPtr) ?? "gzip decompression failed (\(rc))"
                throw TinyASRError.runtimeError(message)
            }
            let size = (try destination.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
            guard size > 0 else {
                throw TinyASRError.runtimeError("unpacked file was empty")
            }
            var receipt = loadReceipt(in: root)
            receipt.files[TinyASRCatalog.unpackedPath(for: file)] = .init(
                sourceSHA256: file.sha256,
                bytes: size)
            try saveReceipt(receipt, in: root)
        }.value
    }

    private func resolveRoute(
        requestedLanguage: String?,
        reader: SpanAudioReader,
        spans: [SpeechSpan]
    ) async throws -> TinyASRCatalog.Route {
        if let code = requestedLanguage?.trimmingCharacters(in: .whitespacesAndNewlines),
           !code.isEmpty,
           code.lowercased() != "auto" {
            guard let route = TinyASRCatalog.route(languageCode: code) else {
                throw TinyASRError.unsupportedLanguage(code)
            }
            return route
        }
        let installed = Self.installedPacks(appSupport: appSupport)
        var candidates: [String] = []
        for pack in installed {
            for candidate in pack.lidCandidates where !candidates.contains(candidate) {
                candidates.append(candidate)
            }
        }
        if !candidates.isEmpty {
            var probe: [Float] = []
            probe.reserveCapacity(Self.maxLidProbeSamples)
            for span in spans {
                let remaining = Self.maxLidProbeSamples - probe.count
                guard remaining > 0 else { break }
                let chunk = try reader.samples(from: span.start, to: span.end)
                probe.append(contentsOf: chunk.prefix(remaining))
            }
            if !probe.isEmpty {
                let lidPtr = try await ensureLidLoaded()
                if let detected = try await Self.runLidDetect(
                    lid: lidPtr,
                    samples: probe,
                    candidates: candidates),
                   let route = TinyASRCatalog.route(languageCode: detected),
                   installed.contains(route.pack) {
                    return route
                }
            }
        }
        if installed.contains(TinyASRCatalog.defaultPack) {
            return TinyASRCatalog.Route(pack: TinyASRCatalog.defaultPack, languageTag: "en")
        }
        if let first = installed.first {
            return TinyASRCatalog.Route(
                pack: first,
                languageTag: first.lidCandidates.first ?? "en")
        }
        throw TinyASRError.missingModelFiles(displayName)
    }

    private func ensureModelLoaded(pack: TinyASRCatalog.Pack) async throws -> NativeModelHandle {
        if let cached = loadedModels[pack.id] {
            return cached
        }
        let generation = lifecycleGeneration
        let root = Self.modelsRoot(appSupport: appSupport)
        let tzf = Self.unpackedURL(for: pack.file, in: root)
        let vad = Self.unpackedURL(for: TinyASRCatalog.sileroVad, in: root)
        guard FileManager.default.fileExists(atPath: tzf.path),
              FileManager.default.fileExists(atPath: vad.path) else {
            throw TinyASRError.missingModelFiles(pack.displayName)
        }
        await ModelRuntimeRegistry.shared.reserve(
            id: Self.runtimeID,
            role: "Transcribe",
            label: displayName,
            estimatedBytes: Self.estimatedRuntimeBytes)
        do {
            let loaded = try await Task.detached(priority: .userInitiated) { () throws -> NativeModelHandle in
                var errorPtr: UnsafeMutablePointer<CChar>?
                guard let ptr = lb_tinyasr_model_load(tzf.path, vad.path, Self.defaultThreads, &errorPtr) else {
                    let message = Self.takeCString(errorPtr) ?? "could not load \(pack.displayName)"
                    throw TinyASRError.runtimeError(message)
                }
                return NativeModelHandle(ptr)
            }.value
            if lifecycleGeneration != generation {
                return loaded
            }
            if let cached = loadedModels[pack.id] {
                return cached
            }
            loadedModels[pack.id] = loaded
            await ModelRuntimeRegistry.shared.register(
                id: Self.runtimeID,
                role: "Transcribe",
                label: displayName,
                estimatedBytes: Self.estimatedRuntimeBytes)
            return loaded
        } catch {
            if loadedModels.isEmpty && loadedLid == nil {
                await ModelRuntimeRegistry.shared.unregister(id: Self.runtimeID)
            }
            throw error
        }
    }

    private func ensureLidLoaded() async throws -> NativeLidHandle {
        if let cached = loadedLid {
            return cached
        }
        let generation = lifecycleGeneration
        let root = Self.modelsRoot(appSupport: appSupport)
        let lid = Self.unpackedURL(for: TinyASRCatalog.tinylid, in: root)
        let vad = Self.unpackedURL(for: TinyASRCatalog.sileroVad, in: root)
        guard FileManager.default.fileExists(atPath: lid.path),
              FileManager.default.fileExists(atPath: vad.path) else {
            throw TinyASRError.missingModelFiles("TinyASR language detector")
        }
        let loaded = try await Task.detached(priority: .userInitiated) { () throws -> NativeLidHandle in
            var errorPtr: UnsafeMutablePointer<CChar>?
            guard let ptr = lb_tinyasr_lid_load(lid.path, vad.path, Self.defaultThreads, &errorPtr) else {
                let message = Self.takeCString(errorPtr) ?? "could not load tinylid"
                throw TinyASRError.runtimeError(message)
            }
            return NativeLidHandle(ptr)
        }.value
        if lifecycleGeneration != generation {
            return loaded
        }
        if let cached = loadedLid {
            return cached
        }
        loadedLid = loaded
        return loaded
    }

    private struct LidJSON: Decodable {
        let language: String?
        let probability: Float
    }

    struct TranscribeWordJSON: Decodable, Equatable {
        let text: String
        let start: Float
        let end: Float
        let join: Bool
    }

    private struct TranscribeJSON: Decodable {
        let text: String
        let words: [TranscribeWordJSON]
    }

    private nonisolated static func runLidDetect(
        lid: NativeLidHandle,
        samples: [Float],
        candidates: [String]
    ) async throws -> String? {
        let csv = candidates.joined(separator: ",")
        return try await Task.detached(priority: .userInitiated) {
            var jsonPtr: UnsafeMutablePointer<CChar>?
            var errorPtr: UnsafeMutablePointer<CChar>?
            let rc = withExtendedLifetime(lid) {
                samples.withUnsafeBufferPointer { buffer in
                    lb_tinyasr_lid_detect(lid.raw, buffer.baseAddress, buffer.count, csv, &jsonPtr, &errorPtr)
                }
            }
            if rc != 0 {
                let message = Self.takeCString(errorPtr) ?? "lid error \(rc)"
                throw TinyASRError.runtimeError(message)
            }
            guard let json = Self.takeCString(jsonPtr),
                  let data = json.data(using: .utf8) else {
                return nil
            }
            return try JSONDecoder().decode(LidJSON.self, from: data).language
        }.value
    }

    private nonisolated static func runTranscribe(
        model: NativeModelHandle,
        samples: [Float],
        languageTag: String,
        phrasesJSON: String?,
        beamWidth: Int32
    ) async throws -> TranscribeJSON {
        try await Task.detached(priority: .userInitiated) {
            var jsonPtr: UnsafeMutablePointer<CChar>?
            var errorPtr: UnsafeMutablePointer<CChar>?
            let rc = withExtendedLifetime(model) {
                samples.withUnsafeBufferPointer { buffer in
                    if let phrasesJSON {
                        return lb_tinyasr_transcribe(
                            model.raw, buffer.baseAddress, buffer.count, languageTag, phrasesJSON, beamWidth, &jsonPtr, &errorPtr)
                    }
                    return lb_tinyasr_transcribe(
                        model.raw, buffer.baseAddress, buffer.count, languageTag, nil, beamWidth, &jsonPtr, &errorPtr)
                }
            }
            if rc != 0 {
                let message = Self.takeCString(errorPtr) ?? "transcribe error \(rc)"
                throw TinyASRError.runtimeError(message)
            }
            guard let json = Self.takeCString(jsonPtr),
                  let data = json.data(using: .utf8) else {
                throw TinyASRError.runtimeError("empty transcription response")
            }
            return try JSONDecoder().decode(TranscribeJSON.self, from: data)
        }.value
    }

    private nonisolated static func takeCString(_ ptr: UnsafeMutablePointer<CChar>?) -> String? {
        guard let ptr else { return nil }
        defer { lb_tinyasr_string_free(ptr) }
        return String(cString: ptr)
    }

    nonisolated static func mergedSpans(
        _ spans: [SpeechSpan],
        maxGap: TimeInterval,
        maxLength: TimeInterval
    ) -> [SpeechSpan] {
        var out: [SpeechSpan] = []
        for span in spans {
            if let last = out.last,
               span.start - last.end <= maxGap,
               span.end - last.start <= maxLength {
                out[out.count - 1] = SpeechSpan(
                    start: last.start,
                    end: span.end,
                    timingPrecision: last.timingPrecision)
            } else {
                out.append(span)
            }
        }
        return out
    }

    nonisolated static func convertWords(
        _ rawWords: [TranscribeWordJSON],
        offset: TimeInterval,
        ceiling: TimeInterval
    ) -> [AlignedWordTiming] {
        var out: [AlignedWordTiming] = []
        out.reserveCapacity(rawWords.count)
        for word in rawWords {
            let trimmed = word.text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty else { continue }
            let rawStart = min(ceiling, max(offset, offset + Double(max(0, word.start))))
            let rawEnd = min(ceiling, max(rawStart, offset + Double(max(0, word.end))))
            let core = trimmed.trimmingCharacters(in: CharacterSet.alphanumerics.inverted)
            if core.isEmpty {
                if !out.isEmpty {
                    let prefix = word.join ? "" : " "
                    out[out.count - 1].text += prefix + trimmed
                    out[out.count - 1].end = max(out[out.count - 1].end, rawEnd)
                }
                continue
            }
            let prevStart = out.last?.start ?? offset
            let start = max(prevStart, rawStart)
            let end = rawEnd > start ? rawEnd : min(ceiling, start + 0.01)
            guard end > start else { continue }
            out.append(AlignedWordTiming(text: trimmed, start: start, end: end))
        }
        return out
    }

    private nonisolated static func report(
        _ update: ModelPreparationUpdate,
        to handler: ModelPreparationProgressHandler?
    ) {
        guard let handler else { return }
        Task { @MainActor in handler(update) }
    }
}

private struct ConfiguredTinyASREngine: TranscriptionEngine {
    let language: String?

    var displayName: String { TinyASREngine.shared.displayName }
    var checkpointIdentity: String { TinyASREngine.shared.checkpointIdentity }
    let supportsStreaming = false
    var speakerAttribution: SpeakerAttributionStrategy { TinyASREngine.shared.speakerAttribution }
    var providesWordTimings: Bool { TinyASREngine.shared.providesWordTimings }

    func prepare(progress: ModelPreparationProgressHandler?) async throws {
        try await TinyASREngine.shared.prepare(language: language, progress: progress)
    }

    func transcribe(audio: URL, language: String?) async throws -> Transcript {
        try await TinyASREngine.shared.transcribe(audio: audio, language: language ?? self.language)
    }

    func transcribe(audio: URL, language: String?, prompt: String?) async throws -> Transcript {
        try await TinyASREngine.shared.transcribe(
            audio: audio,
            language: language ?? self.language,
            prompt: prompt)
    }

    func transcribeForWordAttribution(
        audio: URL,
        language: String?,
        prompt: String?
    ) async throws -> WordTimedTranscript {
        try await TinyASREngine.shared.transcribeForWordAttribution(
            audio: audio,
            language: language ?? self.language,
            prompt: prompt)
    }
}
