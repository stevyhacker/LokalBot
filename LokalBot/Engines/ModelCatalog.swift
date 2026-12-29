import Foundation

struct ModelCatalog {

    enum DraftSpecKind: String, Codable, Equatable, Hashable, Sendable {
        case dflash2 = "draft-dflash2"
        case mtp = "draft-mtp"

        var specType: String { rawValue }

        var defaultNMax: Int {
            switch self {
            case .dflash2: 15
            case .mtp: 3
            }
        }

        var supportsUnifiedInferd: Bool {
            switch self {
            case .dflash2: true
            case .mtp: false
            }
        }
    }

    struct FileShard: Codable, Equatable, Hashable, Sendable {
        let fileName: String
        let url: String
        let sha256: String
        let sizeBytes: Int64
    }

    struct ModelFile: Equatable, Hashable, Sendable {
        let fileName: String
        let url: String
        let sha256: String?
        let sizeBytes: Int64?
    }

    struct VisionProjector: Codable, Equatable, Hashable, Sendable {
        let id: String
        let fileName: String
        let url: String
        let sha256: String
        let sizeBytes: Int64
        let sizeGB: Double

        var catalogEntry: Entry {
            Entry(
                id: id,
                displayName: fileName,
                fileName: fileName,
                url: url,
                sha256: sha256,
                sizeBytes: sizeBytes,
                sizeGB: sizeGB,
                blurb: "Vision projector",
                disablesThinking: false)
        }
    }

    struct Entry: Codable, Identifiable, Hashable {
        let id: String
        let displayName: String
        let fileName: String
        let url: String
        let sha256: String?
        let sizeBytes: Int64?
        let sizeGB: Double
        let blurb: String
        let disablesThinking: Bool
        let visionProjector: VisionProjector?
        let additionalFiles: [FileShard]
        let draftFileName: String?
        let draftSpecKind: DraftSpecKind?
        let optionalDraftFile: FileShard?
        let isLegacy: Bool
        let residentSizeGB: Double?

        enum CodingKeys: String, CodingKey {
            case id, displayName, fileName, url, sha256, sizeBytes, sizeGB, blurb,
                 disablesThinking, visionProjector, additionalFiles, draftFileName,
                 draftSpecKind, optionalDraftFile, isLegacy, residentSizeGB
        }

        init(id: String, displayName: String, fileName: String, url: String,
             sha256: String? = nil, sizeBytes: Int64? = nil,
             sizeGB: Double, blurb: String,
             disablesThinking: Bool,
             visionProjector: VisionProjector? = nil,
             additionalFiles: [FileShard] = [],
             draftFileName: String? = nil,
             draftSpecKind: DraftSpecKind? = nil,
             optionalDraftFile: FileShard? = nil,
             isLegacy: Bool = false,
             residentSizeGB: Double? = nil) {
            self.id = id
            self.displayName = displayName
            self.fileName = fileName
            self.url = url
            self.sha256 = sha256
            self.sizeBytes = sizeBytes
            self.sizeGB = sizeGB
            self.blurb = blurb
            self.disablesThinking = disablesThinking
            self.visionProjector = visionProjector
            self.additionalFiles = additionalFiles
            self.draftFileName = draftFileName
            self.draftSpecKind = draftSpecKind
            self.optionalDraftFile = optionalDraftFile
            self.isLegacy = isLegacy
            self.residentSizeGB = residentSizeGB
        }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            id = try c.decode(String.self, forKey: .id)
            displayName = try c.decode(String.self, forKey: .displayName)
            fileName = try c.decode(String.self, forKey: .fileName)
            url = try c.decode(String.self, forKey: .url)
            sha256 = try c.decodeIfPresent(String.self, forKey: .sha256)
            sizeBytes = try c.decodeIfPresent(Int64.self, forKey: .sizeBytes)
            sizeGB = try c.decode(Double.self, forKey: .sizeGB)
            blurb = try c.decode(String.self, forKey: .blurb)
            disablesThinking = try c.decode(Bool.self, forKey: .disablesThinking)
            visionProjector = try c.decodeIfPresent(VisionProjector.self, forKey: .visionProjector)
            additionalFiles = try c.decodeIfPresent([FileShard].self, forKey: .additionalFiles) ?? []
            draftFileName = try c.decodeIfPresent(String.self, forKey: .draftFileName)
            draftSpecKind = try c.decodeIfPresent(DraftSpecKind.self, forKey: .draftSpecKind)
            optionalDraftFile = try c.decodeIfPresent(FileShard.self, forKey: .optionalDraftFile)
            isLegacy = try c.decodeIfPresent(Bool.self, forKey: .isLegacy) ?? false
            residentSizeGB = try c.decodeIfPresent(Double.self, forKey: .residentSizeGB)
        }

        func encode(to encoder: Encoder) throws {
            var c = encoder.container(keyedBy: CodingKeys.self)
            try c.encode(id, forKey: .id)
            try c.encode(displayName, forKey: .displayName)
            try c.encode(fileName, forKey: .fileName)
            try c.encode(url, forKey: .url)
            try c.encodeIfPresent(sha256, forKey: .sha256)
            try c.encodeIfPresent(sizeBytes, forKey: .sizeBytes)
            try c.encode(sizeGB, forKey: .sizeGB)
            try c.encode(blurb, forKey: .blurb)
            try c.encode(disablesThinking, forKey: .disablesThinking)
            try c.encodeIfPresent(visionProjector, forKey: .visionProjector)
            if !additionalFiles.isEmpty { try c.encode(additionalFiles, forKey: .additionalFiles) }
            try c.encodeIfPresent(draftFileName, forKey: .draftFileName)
            try c.encodeIfPresent(draftSpecKind, forKey: .draftSpecKind)
            try c.encodeIfPresent(optionalDraftFile, forKey: .optionalDraftFile)
            if isLegacy { try c.encode(isLegacy, forKey: .isLegacy) }
            try c.encodeIfPresent(residentSizeGB, forKey: .residentSizeGB)
        }

        var expectedSHA256: String? {
            if let digest = Self.normalizedSHA256(sha256) { return digest }
            guard let fragment = URLComponents(string: url)?.fragment,
                  fragment.hasPrefix("sha256=") else { return nil }
            return Self.normalizedSHA256(String(fragment.dropFirst("sha256=".count)))
        }

        var expectedSizeBytes: Int64? {
            guard let sizeBytes, sizeBytes > 0 else { return nil }
            return sizeBytes
        }

        var primaryFileSizeBytes: Int64? {
            guard let total = expectedSizeBytes else { return nil }
            guard !additionalFiles.isEmpty else { return total }
            let extra = additionalFiles.reduce(Int64(0)) { $0 + $1.sizeBytes }
            let primary = total - extra
            return primary > 0 ? primary : nil
        }

        var files: [ModelFile] {
            let primary = ModelFile(
                fileName: fileName,
                url: url,
                sha256: expectedSHA256,
                sizeBytes: primaryFileSizeBytes)
            let extras = additionalFiles.map {
                ModelFile(fileName: $0.fileName, url: $0.url, sha256: $0.sha256, sizeBytes: $0.sizeBytes)
            }
            return [primary] + extras
        }

        var allManagedFiles: [ModelFile] {
            guard let optionalDraftFile else { return files }
            return files + [ModelFile(
                fileName: optionalDraftFile.fileName,
                url: optionalDraftFile.url,
                sha256: optionalDraftFile.sha256,
                sizeBytes: optionalDraftFile.sizeBytes)]
        }

        var effectiveDraftSpecKind: DraftSpecKind? {
            if let draftSpecKind { return draftSpecKind }
            return draftFileName != nil ? .dflash2 : nil
        }

        var memorySizeGB: Double { residentSizeGB ?? sizeGB }

        private static func normalizedSHA256(_ candidate: String?) -> String? {
            guard let digest = candidate?.lowercased(),
                  digest.count == 64,
                  digest.allSatisfy(\.isHexDigit) else { return nil }
            return digest
        }
    }

    static let previousCompactFallbackID = "qwen3.5-0.8b"
    static let compactFallbackID = "qwen3.5-2b-lokalbot-v4"
    static let recommendedSummarizationID = "qwen4-35b-a3b"
    static let previousQualityCotypingID = "gemma4-e2b-base-q6"
    static let previousV4QualityCotypingID = "gemma4-e2b-lokalbot-v4"
    static let qualityCotypingID = "gemma4-e2b-lokalbot-v4-q5"
    static let recommendedCotypingID = qualityCotypingID
    static let lightweightCotypingID = "lfm2.5-1.2b-instruct"
    static let recommendedCotypingLicenseURL = URL(
        string: "https://ai.google.dev/gemma/apache_2")!
    static let previousDefaultSummarizationID = "qwen3.5-4b"
    static let defaultSummarizationID = "qwen3.5-4b-lokalbot-v4"

    static let keystrokeScaleMaxGB = 7.0

    private static let autocompleteOnlyIDs: Set<String> = [
        qualityCotypingID,
        lightweightCotypingID,
        previousV4QualityCotypingID,
        previousQualityCotypingID,
        "gemma4-e4b-q5-xl",
    ]

    private static let excludedCotypingIDs: Set<String> = [
        compactFallbackID,
        previousCompactFallbackID,
        defaultSummarizationID,
        previousDefaultSummarizationID,
        "gemma4-e4b",
        "granite-4.1-3b",
        "lfm2.5-2.6b",
        "lfm2.5-8b-a1b",
        "ministral-3-3b-instruct-2512",
    ]

    private static let gemma4E4BVisionProjector = VisionProjector(
        id: "gemma4-e4b-mmproj",
        fileName: "gemma-4-E4B-it-mmproj-F16.gguf",
        url: "https://huggingface.co/unsloth/gemma-4-E4B-it-GGUF/resolve/0720adb23527c2cd5ea01d1db067cd960327fdac/mmproj-F16.gguf",
        sha256: "ddf46c21d7078e95338cfc22306b19b276a29a5ad089023449dd54d4b6170a51",
        sizeBytes: 990_372_672,
        sizeGB: 0.99)

    static let entries: [Entry] = [
        Entry(id: defaultSummarizationID, displayName: "Qwen3.5 4B (LokalBot v4)",
              fileName: "Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf",
              url: "https://huggingface.co/stevyhacker/Qwen3.5-4B-LokalBot-GGUF/resolve/b7c9e3308abcf996350e35c9dc97d9590bf6a00a/Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf",
              sha256: "678f3d49c92ece8cd9425bad9e30cd626d35149b00f5dc2b661cb78ad9346ab0",
              sizeBytes: 2_741_241_952,
              sizeGB: 2.74, blurb: "Default Think model fine-tuned for LokalBot notes, memory, and Ask. 16 GB Macs.",
              disablesThinking: true,
              draftFileName: "mtp-Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf",
              draftSpecKind: .mtp,
              optionalDraftFile: FileShard(
                  fileName: "mtp-Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf",
                  url: "https://huggingface.co/stevyhacker/Qwen3.5-4B-LokalBot-GGUF/resolve/785b4d5d8f97943c28411eb706a49321d5b9dd9a/mtp-Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf",
                  sha256: "8aaa0659add1fbcf8f58cda5c237e03058b04b80270dba8ceb781bd5155dfd63",
                  sizeBytes: 607_067_488)),
        Entry(id: compactFallbackID, displayName: "Qwen3.5 2B (LokalBot v4)",
              fileName: "Qwen3.5-2B-LokalBot-v4-Q4_K_M.gguf",
              url: "https://huggingface.co/stevyhacker/Qwen3.5-2B-LokalBot-GGUF/resolve/4efd3b4d7fa1ac2cfea6b5e5bcbfec7d5ae87959/Qwen3.5-2B-LokalBot-v4-Q4_K_M.gguf",
              sha256: "034cc622fa591ed3244a32443c0f7800e938c3d3c46b82a49e968d3e188157e2",
              sizeBytes: 1_285_208_032,
              sizeGB: 1.29, blurb: "Lightweight Think model fine-tuned for LokalBot notes, memory, and Ask. 8 GB Macs.",
              disablesThinking: true),
        Entry(id: "gemma4-12b", displayName: "Gemma 4 12B",
              fileName: "gemma-4-12b-it-Q4_K_M.gguf",
              url: "https://huggingface.co/unsloth/gemma-4-12B-it-GGUF/resolve/d997c805aafe035a8024f961c6e1afd6b30d79a5/gemma-4-12b-it-Q4_K_M.gguf",
              sha256: "43fec98c5102b1c446b4ddd0a9439f1db3a2e1f2e0b8cd143ce1ea619a9403d6",
              sizeBytes: 7_121_860_000,
              sizeGB: 7.12, blurb: "Multimodal-family summary option for screenshot/slide workflows. 24 GB+ Macs.",
              disablesThinking: false,
              visionProjector: VisionProjector(
                  id: "gemma4-12b-mmproj",
                  fileName: "gemma-4-12b-it-mmproj-F16.gguf",
                  url: "https://huggingface.co/unsloth/gemma-4-12B-it-GGUF/resolve/d997c805aafe035a8024f961c6e1afd6b30d79a5/mmproj-F16.gguf",
                  sha256: "91f086971e56d7a7d8d39e271873fccdb49541bd259d6e02c401a4f1cb7a219e",
                  sizeBytes: 175_115_840,
                  sizeGB: 0.18)),
        Entry(id: recommendedSummarizationID, displayName: "Qwen4 35B-A3B",
              fileName: "Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf",
              url: "https://huggingface.co/ggml-org/Qwen4-35B-A3B-GGUF/resolve/06c1bf24df22f0045948928730f4ac8169a81f30/Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf",
              sha256: "3541f3a49fa532033534566924d059f408365636fb0bb7e43743e3a1868e972c",
              sizeBytes: 32_897_838_496,
              sizeGB: 32.90, blurb: "High-performance local option; ~3B active, ~23 GB in memory (lazy PLE on disk). 32 GB+ Macs.",
              disablesThinking: true,
              visionProjector: VisionProjector(
                  id: "qwen4-35b-a3b-mmproj",
                  fileName: "mmproj-Qwen4-35B-A3B-Q8_0.gguf",
                  url: "https://huggingface.co/ggml-org/Qwen4-35B-A3B-GGUF/resolve/06c1bf24df22f0045948928730f4ac8169a81f30/mmproj-Qwen4-35B-A3B-Q8_0.gguf",
                  sha256: "a9a7a9f782a7865bf7df063814d0c7914d4c726979c397f9bcad7bd8a79cc491",
                  sizeBytes: 614_194_208,
                  sizeGB: 0.61),
              additionalFiles: [
                  FileShard(
                      fileName: "Qwen4-35B-A3B-Q4_K_M-00002-of-00003.gguf",
                      url: "https://huggingface.co/ggml-org/Qwen4-35B-A3B-GGUF/resolve/06c1bf24df22f0045948928730f4ac8169a81f30/Qwen4-35B-A3B-Q4_K_M-00002-of-00003.gguf",
                      sha256: "5adee87dac6970b651dae0221d822f8ffbe99f3dbd49b9f654c750ae091a0634",
                      sizeBytes: 27_989_660_224),
                  FileShard(
                      fileName: "Qwen4-35B-A3B-Q4_K_M-00003-of-00003.gguf",
                      url: "https://huggingface.co/ggml-org/Qwen4-35B-A3B-GGUF/resolve/06c1bf24df22f0045948928730f4ac8169a81f30/Qwen4-35B-A3B-Q4_K_M-00003-of-00003.gguf",
                      sha256: "70d8ede707bb6c36bdd91c3d728b76378e61a991177cdcc7b65bee70dde5f5e7",
                      sizeBytes: 4_897_230_240),
              ],
              residentSizeGB: 18.0),
        Entry(id: "muse-glimmer-1.5-30b", displayName: "Muse Glimmer 1.5 30B",
              fileName: "Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf",
              url: "https://huggingface.co/meta-models/Muse-Glimmer-1.5-30B-GGUF/resolve/916bf4e6737f6e99751310a7d4c569f21da516aa/Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf",
              sha256: "ded20b3bb3e98b9872a53e6e4c59b4b2e4c77d793c9559ac5c534d415addeb91",
              sizeBytes: 17_570_253_632,
              sizeGB: 17.57, blurb: "30B dense model with DFlash-2 speculative drafter (~19 GB in memory). Strong real-meeting notes. 32 GB+ Macs.",
              disablesThinking: false,
              visionProjector: VisionProjector(
                  id: "muse-glimmer-1.5-30b-mmproj",
                  fileName: "mmproj-Muse-Glimmer-1.5-30B-INT4.gguf",
                  url: "https://huggingface.co/meta-models/Muse-Glimmer-1.5-30B-GGUF/resolve/916bf4e6737f6e99751310a7d4c569f21da516aa/mmproj-Muse-Glimmer-1.5-30B-INT4.gguf",
                  sha256: "7b7ccaf0d05732d42c6c41add16616086cffdf426c7c55b9460db82429da2827",
                  sizeBytes: 1_664_293_760,
                  sizeGB: 1.66),
              additionalFiles: [
                  FileShard(
                      fileName: "dflash-Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf",
                      url: "https://huggingface.co/meta-models/Muse-Glimmer-1.5-30B-GGUF/resolve/916bf4e6737f6e99751310a7d4c569f21da516aa/dflash-Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf",
                      sha256: "f60ab6dee1087d830cea161e8b9aa0190fe4e1dd857a78caa892aa2664f461d2",
                      sizeBytes: 1_883_980_192),
              ],
              draftFileName: "dflash-Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf",
              draftSpecKind: .dflash2,
              residentSizeGB: 19.0),
        Entry(id: "inkling-2-mini", displayName: "Inkling 2 Mini",
              fileName: "Inkling-2-Mini-IQ4_NL.gguf",
              url: "https://huggingface.co/ggml-org/Inkling-2-Mini-GGUF/resolve/e8a2cecf0e78914f07cc27b9be711a9b2c7561d9/Inkling-2-Mini-IQ4_NL.gguf",
              sha256: "cbdf3fa9dc50a4124977980f37da4f1fa764b0cfe800d275cd43d26ce2a81af4",
              sizeBytes: 17_627_940_768,
              sizeGB: 17.63, blurb: "Strong local reasoning notes, Serbian included; thinks by default, so slower. 32 GB+ Macs.",
              disablesThinking: false),
        Entry(id: qualityCotypingID, displayName: "Gemma 4 E2B (LokalBot v4)",
              fileName: "Gemma-4-E2B-LokalBot-v4-i1-Q5_K_M-pleQ4K.gguf",
              url: "https://huggingface.co/stevyhacker/Gemma-4-E2B-LokalBot-GGUF/resolve/58300b1a9d5545fe8225e73e6dc72db3cb5090c4/Gemma-4-E2B-LokalBot-v4-i1-Q5_K_M-pleQ4K.gguf",
              sha256: "fac8a71506ef985292edb5c1ef190ea07288a6cca2aba0428b07d0f5feefbdf4",
              sizeBytes: 3_021_725_952,
              sizeGB: 3.02, blurb: "Default autocomplete model fine-tuned for LokalBot completions and memory grounding. 16 GB+ Macs.",
              disablesThinking: false),
        Entry(id: lightweightCotypingID, displayName: "LFM2.5 1.2B Instruct",
              fileName: "LFM2.5-1.2B-Instruct-Q4_K_M.gguf",
              url: "https://huggingface.co/unsloth/LFM2.5-1.2B-Instruct-GGUF/resolve/bf1ebe055f24ddd24f3622d933a63b42606773f3/LFM2.5-1.2B-Instruct-Q4_K_M.gguf",
              sha256: "856aeee6d85ac684b1db8dee48795b44fc06731ecda03aee36ece682413a9b9a",
              sizeBytes: 730_895_584,
              sizeGB: 0.73, blurb: "Lightweight, English-first autocomplete alternative. Under 1 GB.",
              disablesThinking: false),
        Entry(id: previousCompactFallbackID, displayName: "Qwen3.5 0.8B",
              fileName: "Qwen3.5-0.8B-Q4_K_M.gguf",
              url: "https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF/resolve/6ab461498e2023f6e3c1baea90a8f0fe38ab64d0/Qwen3.5-0.8B-Q4_K_M.gguf",
              sha256: "bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517",
              sizeBytes: 532_517_120,
              sizeGB: 0.53, blurb: "Previous tiny lightweight fallback for short meetings and 8 GB Macs.",
              disablesThinking: true,
              visionProjector: VisionProjector(
                  id: "qwen3.5-0.8b-mmproj",
                  fileName: "Qwen3.5-0.8B-mmproj-F16.gguf",
                  url: "https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF/resolve/6ab461498e2023f6e3c1baea90a8f0fe38ab64d0/mmproj-F16.gguf",
                  sha256: "56e4c6cfe73b0c82e3e82bc518d7591997e61d81f723fc41a586f4fa69ea2453",
                  sizeBytes: 204_987_232,
                  sizeGB: 0.20),
              isLegacy: true),
        Entry(id: previousDefaultSummarizationID, displayName: "Qwen3.5 4B",
              fileName: "Qwen3.5-4B-Q4_K_M.gguf",
              url: "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/e87f176479d0855a907a41277aca2f8ee7a09523/Qwen3.5-4B-Q4_K_M.gguf",
              sha256: "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4",
              sizeBytes: 2_740_937_888,
              sizeGB: 2.8, blurb: "Stock Qwen3.5 4B baseline for local summaries and long context. 16 GB Macs.",
              disablesThinking: true,
              visionProjector: VisionProjector(
                  id: "qwen3.5-4b-mmproj",
                  fileName: "Qwen3.5-4B-mmproj-F16.gguf",
                  url: "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/e87f176479d0855a907a41277aca2f8ee7a09523/mmproj-F16.gguf",
                  sha256: "cd88edcf8d031894960bb0c9c5b9b7e1fea6ebee02b9f7ce925a00d12891f864",
                  sizeBytes: 672_423_616,
                  sizeGB: 0.67),
              isLegacy: true),
        Entry(id: "qwen3.6-35b-a3b", displayName: "Qwen3.6 35B-A3B",
              fileName: "Qwen3.6-35B-A3B-UD-IQ4_XS.gguf",
              url: "https://huggingface.co/unsloth/Qwen3.6-35B-A3B-GGUF/resolve/a483e9e6cbd595906af30beda3187c2663a1118c/Qwen3.6-35B-A3B-UD-IQ4_XS.gguf",
              sha256: "649d7508507b84638732c4f52c24c8b15843c6dca2f3ff793ae07c14a67ebbb3",
              sizeBytes: 17_730_509_792,
              sizeGB: 17.73, blurb: "Previous 35B MoE option (~3B active), superseded by Qwen4 35B-A3B. 32 GB+ Macs.",
              disablesThinking: true,
              visionProjector: VisionProjector(
                  id: "qwen3.6-35b-a3b-mmproj",
                  fileName: "Qwen3.6-35B-A3B-mmproj-F16.gguf",
                  url: "https://huggingface.co/unsloth/Qwen3.6-35B-A3B-GGUF/resolve/a483e9e6cbd595906af30beda3187c2663a1118c/mmproj-F16.gguf",
                  sha256: "8971ee4f331ff0a4c609374f32984b3d4e6dc086c0aa35f1d637fad1829e887f",
                  sizeBytes: 899_283_680,
                  sizeGB: 0.90),
              isLegacy: true),
        Entry(id: "qwen3.6-27b", displayName: "Qwen3.6 27B",
              fileName: "Qwen3.6-27B-Q4_K_M.gguf",
              url: "https://huggingface.co/unsloth/Qwen3.6-27B-GGUF/resolve/82d411acf4a06cfb8d9b073a5211bf410bfc29bf/Qwen3.6-27B-Q4_K_M.gguf",
              sha256: "5ed60d0af4650a854b1755bd392f9aef4872643dc25a254bc68043fa638392a0",
              sizeBytes: 16_817_244_384,
              sizeGB: 16.8, blurb: "Legacy dense summary option. Best on 32 GB+ Macs.",
              disablesThinking: true,
              visionProjector: VisionProjector(
                  id: "qwen3.6-27b-mmproj",
                  fileName: "Qwen3.6-27B-mmproj-F16.gguf",
                  url: "https://huggingface.co/unsloth/Qwen3.6-27B-GGUF/resolve/82d411acf4a06cfb8d9b073a5211bf410bfc29bf/mmproj-F16.gguf",
                  sha256: "eacf610d1ee4bd5ed0197a0777dd8f4fceb8eefa27009067c7d496cb68fbde45",
                  sizeBytes: 927_607_360,
                  sizeGB: 0.93),
              isLegacy: true),
        Entry(id: "qwen3.5-2b", displayName: "Qwen3.5 2B",
              fileName: "Qwen3.5-2B-Q4_K_M.gguf",
              url: "https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/f6d5376be1edb4d416d56da11e5397a961aca8ae/Qwen3.5-2B-Q4_K_M.gguf",
              sha256: "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223",
              sizeBytes: 1_280_835_840,
              sizeGB: 1.28, blurb: "Lightweight multilingual option. Any Apple Silicon Mac.",
              disablesThinking: true,
              visionProjector: VisionProjector(
                  id: "qwen3.5-2b-mmproj",
                  fileName: "Qwen3.5-2B-mmproj-F16.gguf",
                  url: "https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/f6d5376be1edb4d416d56da11e5397a961aca8ae/mmproj-F16.gguf",
                  sha256: "7035e9cb8d7c6a9681d07eef9a364783e86ea4cd73faab2eabb4f43a101830c7",
                  sizeBytes: 668_227_264,
                  sizeGB: 0.67),
              isLegacy: true),
        Entry(id: previousV4QualityCotypingID, displayName: "Gemma 4 E2B (LokalBot v4, Q6)",
              fileName: "Gemma-4-E2B-LokalBot-v4-i1-Q6_K.gguf",
              url: "https://huggingface.co/stevyhacker/Gemma-4-E2B-LokalBot-GGUF/resolve/e089648312aee558514a13dbbd4efb19a0b3eb25/Gemma-4-E2B-LokalBot-v4-i1-Q6_K.gguf",
              sha256: "ea8c01dd28abaae0a6664eb9c1324f6bf6cd0ffef99dace496510f7cceb40581",
              sizeBytes: 3_845_323_008,
              sizeGB: 3.85, blurb: "Higher-bit Q6_K variant of Gemma 4 E2B (LokalBot v4). 16 GB+ Macs.",
              disablesThinking: false,
              isLegacy: true),
        Entry(id: previousQualityCotypingID, displayName: "Gemma 4 E2B Base (Autocomplete)",
              fileName: "gemma-4-E2B.i1-Q6_K.gguf",
              url: "https://huggingface.co/mradermacher/gemma-4-E2B-i1-GGUF/resolve/a9bf638e53783fc93778f357cc5c672eab5393b1/gemma-4-E2B.i1-Q6_K.gguf",
              sha256: "20f49b221691c71d955e1d5a840b6e26329db4a5e1626f702fa4226e80a9c629",
              sizeBytes: 3_845_328_608,
              sizeGB: 3.85, blurb: "Stock Gemma 4 E2B Base autocomplete baseline. 16 GB+ Macs.",
              disablesThinking: false,
              isLegacy: true),
        Entry(id: "gemma4-e4b-q5-xl", displayName: "Gemma 4 E4B (Q5 XL)",
              fileName: "gemma-4-E4B-it-UD-Q5_K_XL.gguf",
              url: "https://huggingface.co/unsloth/gemma-4-E4B-it-GGUF/resolve/0720adb23527c2cd5ea01d1db067cd960327fdac/gemma-4-E4B-it-UD-Q5_K_XL.gguf",
              sha256: "5fb55145c335edd0c2e0cdd7505ed1557cd346787449479be65094c6f5b016c6",
              sizeBytes: 6_656_152_736,
              sizeGB: 6.66, blurb: "Higher-capacity cotyping option (Q5 XL quant). 16 GB+ Macs.",
              disablesThinking: false,
              visionProjector: gemma4E4BVisionProjector,
              isLegacy: true),
        Entry(id: "lfm2.5-8b-a1b", displayName: "LFM2.5 8B (MoE)",
              fileName: "LFM2.5-8B-A1B-Q4_K_M.gguf",
              url: "https://huggingface.co/LiquidAI/LFM2.5-8B-A1B-GGUF/resolve/dfd5fdcad7a1c0d31473fb4ca443b8befbacddf0/LFM2.5-8B-A1B-Q4_K_M.gguf",
              sha256: "4923ec14f06b968b74d663e5949867d2d9c3bf13a20b8be1a9f9af39989b2bb0",
              sizeBytes: 5_155_564_768,
              sizeGB: 5.16, blurb: "Fast meeting summaries; ~1B active. 16 GB Macs.",
              disablesThinking: false,
              isLegacy: true),
        Entry(id: "gemma4-e4b", displayName: "Gemma 4 E4B (Legacy)",
              fileName: "gemma-4-E4B-it-Q4_K_M.gguf",
              url: "https://huggingface.co/unsloth/gemma-4-E4B-it-GGUF/resolve/0720adb23527c2cd5ea01d1db067cd960327fdac/gemma-4-E4B-it-Q4_K_M.gguf",
              sha256: "519b9793ed6ce0ff530f1b7c96e848e08e49e7af4d57bb97f76215963a54146d",
              sizeBytes: 4_977_169_568,
              sizeGB: 4.98, blurb: "Legacy edge-optimized option. 16 GB Macs.",
              disablesThinking: false,
              visionProjector: gemma4E4BVisionProjector,
              isLegacy: true),
        Entry(id: "lfm2.5-2.6b", displayName: "LFM2.5 2.6B Reasoning",
              fileName: "LFM2.5-2.6B-Q4_K_M.gguf",
              url: "https://huggingface.co/LiquidAI/LFM2.5-2.6B-GGUF/resolve/b22e29ebf6249a8c9fcdda36914743e9980595c4/LFM2.5-2.6B-Q4_K_M.gguf",
              sha256: "79fdf00351b46cf26f020aead28d01889886be87c55fa0eb907e6f9b00bfee14",
              sizeBytes: 1_674_454_848,
              sizeGB: 1.67, blurb: "Experimental compact reasoning model for summaries and extraction. 16 GB Macs.",
              disablesThinking: false,
              isLegacy: true),
        Entry(id: "granite-4.1-3b", displayName: "Granite 4.1 3B (Experimental)",
              fileName: "granite-4.1-3b-Q4_K_M.gguf",
              url: "https://huggingface.co/ibm-granite/granite-4.1-3b-GGUF/resolve/ab4701481089b58a082ef63cc1cee738887293ff/granite-4.1-3b-Q4_K_M.gguf",
              sha256: "662b0626cd58f443baea23559b469df6576a81d349649c59413b36a9fb32eb29",
              sizeBytes: 2_099_501_664,
              sizeGB: 2.10, blurb: "Experimental 3B Think model for summaries, extraction, and JSON. 16 GB Macs.",
              disablesThinking: false,
              isLegacy: true),
        Entry(id: "ministral-3-3b-instruct-2512",
              displayName: "Ministral 3 3B Instruct (Experimental)",
              fileName: "Ministral-3-3B-Instruct-2512-Q4_K_M.gguf",
              url: "https://huggingface.co/mistralai/Ministral-3-3B-Instruct-2512-GGUF/resolve/eb599d408350ea2bb60452cb86be7c7b2fc28227/Ministral-3-3B-Instruct-2512-Q4_K_M.gguf",
              sha256: "9ed150d4367e68df0ac8e1540f6ddc65b42d0ee26378329d1ecbca60f93fc5f8",
              sizeBytes: 2_147_023_008,
              sizeGB: 2.15, blurb: "Experimental 3B Think model with native JSON and long context. 16 GB Macs.",
              disablesThinking: false,
              isLegacy: true),
    ]

    static func entry(id: String) -> Entry? { entries.first { $0.id == id } }

    static func selectableEntries(custom: [Entry]) -> [Entry] {
        entries + custom.filter { customEntry in
            !entries.contains { $0.id == customEntry.id || $0.fileName == customEntry.fileName }
        }
    }

    static func mainLLMEntries(custom: [Entry],
                               keeping selectedIDs: Set<String> = [],
                               downloadedIDs: Set<String> = []) -> [Entry] {
        let customIDs = Set(custom.map(\.id))
        return selectableEntries(custom: custom).filter { entry in
            if selectedIDs.contains(entry.id) { return true }
            if customIDs.contains(entry.id) { return true }
            return !autocompleteOnlyIDs.contains(entry.id)
                && (!entry.isLegacy || downloadedIDs.contains(entry.id))
        }
    }

    static func keystrokeScaleEntries(custom: [Entry],
                                      keeping selectedID: String? = nil,
                                      keepingIDs: Set<String> = [],
                                      downloadedIDs: Set<String> = []) -> [Entry] {
        let customIDs = Set(custom.map(\.id))
        var kept = keepingIDs
        if let selectedID { kept.insert(selectedID) }
        return selectableEntries(custom: custom).filter { entry in
            if kept.contains(entry.id) { return true }
            if customIDs.contains(entry.id) { return true }
            return entry.sizeGB < keystrokeScaleMaxGB
                && !excludedCotypingIDs.contains(entry.id)
                && (!entry.isLegacy || downloadedIDs.contains(entry.id))
        }
    }

    static func entry(id: String, custom: [Entry]) -> Entry? {
        selectableEntries(custom: custom).first { $0.id == id }
    }

    static func localURL(for entry: Entry, storage: StorageManager) -> URL? {
        let folder = storage.rootURL.appendingPathComponent("models", isDirectory: true)
        for file in entry.files {
            let downloaded = folder.appendingPathComponent(file.fileName)
            guard ModelFileValidator.looksLikeGGUF(downloaded) else { return nil }
        }
        return folder.appendingPathComponent(entry.fileName)
    }

    static func hasAnyLocalFiles(for entry: Entry, storage: StorageManager) -> Bool {
        let folder = storage.rootURL.appendingPathComponent("models", isDirectory: true)
        let fileManager = FileManager.default
        return entry.allManagedFiles.contains { file in
            fileManager.fileExists(atPath: folder.appendingPathComponent(file.fileName).path)
        }
    }

    static func shouldRemoveVisionProjector(for entry: Entry, storage: StorageManager) -> Bool {
        guard let projector = entry.visionProjector else { return false }
        let sharedWithOtherDownloaded = entries.contains { other in
            other.id != entry.id
                && other.visionProjector?.fileName == projector.fileName
                && hasAnyLocalFiles(for: other, storage: storage)
        }
        return !sharedWithOtherDownloaded
    }

    static func localVisionProjectorURL(for entry: Entry, storage: StorageManager) -> URL? {
        guard let projector = entry.visionProjector else { return nil }
        return localURL(for: projector.catalogEntry, storage: storage)
    }
}

enum ModelFileValidator {
    static func looksLikeGGUF(_ url: URL) -> Bool {
        guard let handle = try? FileHandle(forReadingFrom: url) else { return false }
        defer { try? handle.close() }
        return (try? handle.read(upToCount: 4)) == Data("GGUF".utf8)
    }
}
