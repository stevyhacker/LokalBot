use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use flate2::read::GzDecoder;
use lokalbot_core::LibraryPaths;
use serde::{Deserialize, Serialize};

use crate::models::{self, HuggingFaceFiles, ModelDownload, PinnedFile, TINYASR_MODEL};

pub const TINYASR_REPO: &str = "TelegramMessenger/TinyASR";
pub const TINYASR_REVISION: &str = "7a22af6ecb5b28aab96afb92be6b528b079a4d7d";
pub const TINYASR_DEFAULT_PACK: &str = "en-ru-uk";
pub const TINYASR_PACK_ID_PREFIX: &str = "tinyasr-pack:";

pub const TINYASR_VAD_FILE: PinnedFile = PinnedFile {
    path: "models/silero_vad.onnx.gz",
    size: 1_936_861,
    sha256: "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
};

pub const TINYASR_LID_FILE: PinnedFile = PinnedFile {
    path: "models/tinylid.bin.gz",
    size: 3_877_996,
    sha256: "40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876",
};

pub const TINYASR_ALL_HF_FILES: HuggingFaceFiles = HuggingFaceFiles {
    repo: "TelegramMessenger/TinyASR",
    revision: "7a22af6ecb5b28aab96afb92be6b528b079a4d7d",
    files: &[
        PinnedFile {
            path: "models/silero_vad.onnx.gz",
            size: 1_936_861,
            sha256: "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
        },
        PinnedFile {
            path: "models/tinylid.bin.gz",
            size: 3_877_996,
            sha256: "40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876",
        },
        PinnedFile {
            path: "models/en-ru-uk.tzf.gz",
            size: 33_400_935,
            sha256: "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53",
        },
        PinnedFile {
            path: "models/bg-sr-hr-bs-sl-mk.tzf.gz",
            size: 36_792_910,
            sha256: "5a0818f88129b4ca15a6e5684901329a056661d9b8b8025d69ac8bb242d9d189",
        },
        PinnedFile {
            path: "models/fr-de.tzf.gz",
            size: 32_274_593,
            sha256: "bad824503ae2250abab9004e36e863746e540209e01200a2294314e185a6b226",
        },
        PinnedFile {
            path: "models/en-es-it-pt.tzf.gz",
            size: 32_201_841,
            sha256: "7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20",
        },
        PinnedFile {
            path: "models/nl-sv-no-da-is-af.tzf.gz",
            size: 38_278_216,
            sha256: "f3953e13b986071c11fc333ae6d9ca973fc0a67e9364fb5203e4ac7082e8d234",
        },
        PinnedFile {
            path: "models/pl-cs-sk.tzf.gz",
            size: 31_813_763,
            sha256: "66ecf9a7b787e9dc77e8b1eb56357e38f309101ea8c531825b34961f8da891fd",
        },
        PinnedFile {
            path: "models/tr-az.tzf.gz",
            size: 31_313_496,
            sha256: "8c24de3262e4615cb0734a32be7ebf9e48eaddf60d9a9bfd4f95d16bb0691a78",
        },
        PinnedFile {
            path: "models/zh.tzf.gz",
            size: 37_248_428,
            sha256: "533cd1ccf30fc6f4e0308dfa81f80f0323bacc51a927c1850a24e7a8e176bb59",
        },
        PinnedFile {
            path: "models/yue.tzf.gz",
            size: 39_728_127,
            sha256: "8e7cce5aed5c546930259bb7f0eb5073b72194c2a403775b5b30e00c32fec29e",
        },
        PinnedFile {
            path: "models/ja.tzf.gz",
            size: 38_764_152,
            sha256: "a45ae9ceefd835f445129186d305162ee40a2c7603b2c8bd762e4a51cbb303d7",
        },
        PinnedFile {
            path: "models/ko.tzf.gz",
            size: 37_771_646,
            sha256: "90628502ceb88b0d06f7d47a0d01f2a2c5be7ff5df940050c8a58837396a24f0",
        },
        PinnedFile {
            path: "models/ar.tzf.gz",
            size: 31_288_180,
            sha256: "ab77dcb6a17fd2b4b0d0ecf1534f6b1147ab28dbabcd6e5a4c4340bdd5eeb4e3",
        },
        PinnedFile {
            path: "models/hi-mr-ur.tzf.gz",
            size: 31_845_582,
            sha256: "e3e961db0dfb0fc7508b70015280a1e7aae97d5a458840ca08b7d475e59a94ed",
        },
        PinnedFile {
            path: "models/th-lo.tzf.gz",
            size: 36_804_870,
            sha256: "0293cfe94a3a344c308365e348570427d6436f7bcc737da961d69eedc4c2b7d8",
        },
        PinnedFile {
            path: "models/vi.tzf.gz",
            size: 36_794_068,
            sha256: "57435cb0ccc03aabd571b15fe550dcb5474f7abc75d4e7f541aaa7d5cf6d25fe",
        },
        PinnedFile {
            path: "models/id-ms.tzf.gz",
            size: 31_307_736,
            sha256: "5f4dc3a9a59b4ffbac3dfcef3cbd487c1859cb3967f38c1400e7a85230ae7eac",
        },
        PinnedFile {
            path: "models/fa.tzf.gz",
            size: 35_815_690,
            sha256: "88dce8f9af55e337f325834222808017fe5764a35e5a8ac52375b4779808e71f",
        },
        PinnedFile {
            path: "models/he.tzf.gz",
            size: 37_799_563,
            sha256: "dcda824d137c690816796803af6dfccaab82beb3a1d9387e446803b12aa2d365",
        },
        PinnedFile {
            path: "models/el.tzf.gz",
            size: 35_845_004,
            sha256: "d3f8672c1908d2bcc34c92ee33b32ea89deea0c0e94559b923d5b4a7f3cc2361",
        },
        PinnedFile {
            path: "models/hu-fi-et.tzf.gz",
            size: 37_774_766,
            sha256: "1a9748a89206e1dd0d34111d36e9c26e6ce81118da9258287601adcaaebca353",
        },
        PinnedFile {
            path: "models/ro-sq.tzf.gz",
            size: 36_809_390,
            sha256: "3ded1e7a2330cf38ebabbf1521d90f91ab6f3c32fbf01be009910fc190546d91",
        },
        PinnedFile {
            path: "models/lt-lv.tzf.gz",
            size: 36_807_639,
            sha256: "908d833e27a77289c20ff114b9567e45836d33eb7b79af037df649906b7d6991",
        },
        PinnedFile {
            path: "models/ka-hy.tzf.gz",
            size: 36_813_389,
            sha256: "28977ea8f4dae34968e1bc8f717dc8c34773fdbad97e5991c4fa369e22e5d73b",
        },
        PinnedFile {
            path: "models/kk-ky.tzf.gz",
            size: 37_766_858,
            sha256: "9af0bc3bb49824d7c5e02a9f81118b19d5d8984af75479a8ab18e8e0ccc7bd12",
        },
        PinnedFile {
            path: "models/uz.tzf.gz",
            size: 34_192_838,
            sha256: "28593eb4d94907077162a508c3953913e25ee1ae7e1c49888812e86e4a955546",
        },
        PinnedFile {
            path: "models/tg.tzf.gz",
            size: 36_742_394,
            sha256: "362f72d70df36b7c7dfeb78b440165d2c3035468dcb39eed0997aa371ebe2f69",
        },
        PinnedFile {
            path: "models/tk.tzf.gz",
            size: 36_778_359,
            sha256: "17c8a03f92f6a80f3d20536fea81b685b8fe801f7b2226c767cf0f27fb27c967",
        },
        PinnedFile {
            path: "models/tt-ba.tzf.gz",
            size: 37_754_681,
            sha256: "3417ec872ce7cd9fff0935534a01d788d05b66d5c3e1b6c84f2b46d020442052",
        },
        PinnedFile {
            path: "models/mn.tzf.gz",
            size: 36_715_471,
            sha256: "4ad0c074a4996f2e7de27a96504b5967fb53dc218b1c701c7c7b34d87f50f295",
        },
        PinnedFile {
            path: "models/my.tzf.gz",
            size: 35_838_550,
            sha256: "d0deec7b8c745e5f66424c3b98e745d300b0c5f881372a040216dfcbdffda7ce",
        },
        PinnedFile {
            path: "models/en-km.tzf.gz",
            size: 30_127_841,
            sha256: "3c967ecf85208ef859f8610084df306b844f01a82f072aeda1413f960774d590",
        },
        PinnedFile {
            path: "models/am.tzf.gz",
            size: 36_730_123,
            sha256: "51a75b6df8bdc1b1d220015c5a9849499dfe63b8e1c59b7e9d4fa5777f6bb827",
        },
        PinnedFile {
            path: "models/be.tzf.gz",
            size: 36_771_925,
            sha256: "550c75a2e67f7d9a8f9a294a30d174ea3d4e6823035ce7905581f034c406f744",
        },
        PinnedFile {
            path: "models/bn.tzf.gz",
            size: 35_834_382,
            sha256: "acf676cdf33b97072f83224a5af7af105f1a4d86d7e448b6a4afc5d387cba791",
        },
        PinnedFile {
            path: "models/gu-bn-pa-si-or-as.tzf.gz",
            size: 38_290_793,
            sha256: "5199fb8981ed019731d7baa1b078043607814b9c10ee76f0ef741a4583d9c83d",
        },
        PinnedFile {
            path: "models/ta-te-kn-ml.tzf.gz",
            size: 38_749_394,
            sha256: "650a602c38c3472f0edc7aed79419fa059dc1b8887dc2e49e2333503add04853",
        },
        PinnedFile {
            path: "models/ku.tzf.gz",
            size: 36_787_158,
            sha256: "142e1985f19571e75761fecd7d40d27d67f6c21090e4245cdebbb28205b08ae8",
        },
    ],
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TinyAsrPack {
    pub id: &'static str,
    pub display_name: &'static str,
    pub file: PinnedFile,
    pub lid_candidates: &'static [&'static str],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TinyAsrRoute {
    pub pack: &'static TinyAsrPack,
    pub language_tag: &'static str,
}

macro_rules! pack {
    ($id:literal, $name:literal, $index:expr, $cands:expr) => {
        TinyAsrPack {
            id: $id,
            display_name: $name,
            file: TINYASR_ALL_HF_FILES.files[$index],
            lid_candidates: $cands,
        }
    };
}

pub const TINYASR_PACKS: &[TinyAsrPack] = &[
    pack!(
        "en-ru-uk",
        "TinyASR English / Russian / Ukrainian",
        2,
        &["en", "ru", "uk"]
    ),
    pack!(
        "bg-sr-hr-bs-sl-mk",
        "TinyASR South Slavic",
        3,
        &["bg", "sr_latn", "hr", "bs", "sl", "mk"]
    ),
    pack!("fr-de", "TinyASR French / German", 4, &["fr", "de"]),
    pack!(
        "en-es-it-pt",
        "TinyASR Spanish / Italian / Portuguese",
        5,
        &["es", "it", "pt"]
    ),
    pack!(
        "nl-sv-no-da-is-af",
        "TinyASR Dutch / Nordic / Afrikaans",
        6,
        &["nl", "sv", "no-Bokmål", "da", "is", "af"]
    ),
    pack!(
        "pl-cs-sk",
        "TinyASR Polish / Czech / Slovak",
        7,
        &["pl", "cs", "sk"]
    ),
    pack!("tr-az", "TinyASR Turkish / Azerbaijani", 8, &["tr", "az"]),
    pack!("zh", "TinyASR Chinese (Mandarin)", 9, &["zh-Hans"]),
    pack!("yue", "TinyASR Chinese (Cantonese)", 10, &["yue"]),
    pack!("ja", "TinyASR Japanese", 11, &["ja"]),
    pack!("ko", "TinyASR Korean", 12, &["ko"]),
    pack!("ar", "TinyASR Arabic", 13, &["ar"]),
    pack!(
        "hi-mr-ur",
        "TinyASR Hindi / Marathi / Urdu",
        14,
        &["hi", "mr", "ur"]
    ),
    pack!("th-lo", "TinyASR Thai / Lao", 15, &["th", "lo"]),
    pack!("vi", "TinyASR Vietnamese", 16, &["vi"]),
    pack!("id-ms", "TinyASR Indonesian / Malay", 17, &["id", "ms"]),
    pack!("fa", "TinyASR Persian", 18, &["fa"]),
    pack!("he", "TinyASR Hebrew", 19, &["he"]),
    pack!("el", "TinyASR Greek", 20, &["el"]),
    pack!(
        "hu-fi-et",
        "TinyASR Hungarian / Finnish / Estonian",
        21,
        &["hu", "fi", "et"]
    ),
    pack!("ro-sq", "TinyASR Romanian / Albanian", 22, &["ro", "sq"]),
    pack!("lt-lv", "TinyASR Lithuanian / Latvian", 23, &["lt", "lv"]),
    pack!("ka-hy", "TinyASR Georgian / Armenian", 24, &["ka", "hy"]),
    pack!("kk-ky", "TinyASR Kazakh / Kyrgyz", 25, &["kk", "ky"]),
    pack!("uz", "TinyASR Uzbek", 26, &["uz-Latn"]),
    pack!("tg", "TinyASR Tajik", 27, &["tg"]),
    pack!("tk", "TinyASR Turkmen", 28, &["tk"]),
    pack!("tt-ba", "TinyASR Tatar / Bashkir", 29, &["tt", "ba"]),
    pack!("mn", "TinyASR Mongolian", 30, &["mn"]),
    pack!("my", "TinyASR Burmese", 31, &["my"]),
    pack!("en-km", "TinyASR Khmer", 32, &["km"]),
    pack!("am", "TinyASR Amharic", 33, &["am"]),
    pack!("be", "TinyASR Belarusian", 34, &["be"]),
    pack!("bn", "TinyASR Bengali", 35, &["bn"]),
    pack!(
        "gu-bn-pa-si-or-as",
        "TinyASR Gujarati / Punjabi / Sinhala / Odia / Assamese",
        36,
        &["gu", "pa", "si", "or", "as"]
    ),
    pack!(
        "ta-te-kn-ml",
        "TinyASR Tamil / Telugu / Kannada / Malayalam",
        37,
        &["ta", "te", "kn", "ml"]
    ),
    pack!("ku", "TinyASR Kurdish", 38, &["ku-Kurmanji"]),
];

pub fn find_pack(id: &str) -> Option<&'static TinyAsrPack> {
    TINYASR_PACKS.iter().find(|pack| pack.id == id)
}

pub fn default_pack() -> &'static TinyAsrPack {
    &TINYASR_PACKS[0]
}

pub fn pack_virtual_id(pack_id: &str) -> String {
    format!("{TINYASR_PACK_ID_PREFIX}{pack_id}")
}

pub fn parse_pack_virtual_id(id: &str) -> Option<&'static TinyAsrPack> {
    id.strip_prefix(TINYASR_PACK_ID_PREFIX).and_then(find_pack)
}

pub fn route_language(code: &str) -> Option<TinyAsrRoute> {
    let normalized = code.trim().to_lowercase().replace('_', "-");
    if normalized.is_empty() || normalized == "auto" {
        return None;
    }
    let (pack_id, tag) = match normalized.as_str() {
        "en" => ("en-ru-uk", "en"),
        "ru" => ("en-ru-uk", "ru"),
        "uk" => ("en-ru-uk", "uk"),
        "bg" => ("bg-sr-hr-bs-sl-mk", "bg"),
        "sr" | "sr-latn" => ("bg-sr-hr-bs-sl-mk", "sr_latn"),
        "sr-cyrl" => ("bg-sr-hr-bs-sl-mk", "sr"),
        "hr" => ("bg-sr-hr-bs-sl-mk", "hr"),
        "bs" | "cnr" | "bcms" => ("bg-sr-hr-bs-sl-mk", "bs"),
        "sl" => ("bg-sr-hr-bs-sl-mk", "sl"),
        "mk" => ("bg-sr-hr-bs-sl-mk", "mk"),
        "fr" => ("fr-de", "fr"),
        "de" => ("fr-de", "de"),
        "es" => ("en-es-it-pt", "es"),
        "it" => ("en-es-it-pt", "it"),
        "pt" | "pt-pt" | "pt-br" => ("en-es-it-pt", "pt"),
        "nl" => ("nl-sv-no-da-is-af", "nl"),
        "sv" => ("nl-sv-no-da-is-af", "sv"),
        "no" | "nb" | "no-bokmal" | "no-bokmål" => ("nl-sv-no-da-is-af", "no-Bokmål"),
        "nn" | "no-nynorsk" => ("nl-sv-no-da-is-af", "no-Nynorsk"),
        "da" => ("nl-sv-no-da-is-af", "da"),
        "is" => ("nl-sv-no-da-is-af", "is"),
        "af" => ("nl-sv-no-da-is-af", "af"),
        "pl" => ("pl-cs-sk", "pl"),
        "cs" => ("pl-cs-sk", "cs"),
        "sk" => ("pl-cs-sk", "sk"),
        "tr" => ("tr-az", "tr"),
        "az" => ("tr-az", "az"),
        "zh" | "zh-hans" => ("zh", "zh-Hans"),
        "zh-hant" => ("zh", "zh-Hant"),
        "yue" => ("yue", "yue"),
        "ja" => ("ja", "ja"),
        "ja-hira" => ("ja", "ja-Hira"),
        "ja-kana" => ("ja", "ja-Kana"),
        "ko" => ("ko", "ko"),
        "ar" => ("ar", "ar"),
        "ar-eg" => ("ar", "ar-EG"),
        "hi" => ("hi-mr-ur", "hi"),
        "hi-deva" => ("hi-mr-ur", "hi-Deva"),
        "mr" => ("hi-mr-ur", "mr"),
        "mr-deva" => ("hi-mr-ur", "mr-Deva"),
        "ur" => ("hi-mr-ur", "ur"),
        "th" => ("th-lo", "th"),
        "lo" => ("th-lo", "lo"),
        "vi" => ("vi", "vi"),
        "id" => ("id-ms", "id"),
        "ms" => ("id-ms", "ms"),
        "fa" => ("fa", "fa"),
        "he" | "iw" => ("he", "he"),
        "el" => ("el", "el"),
        "hu" => ("hu-fi-et", "hu"),
        "fi" => ("hu-fi-et", "fi"),
        "et" => ("hu-fi-et", "et"),
        "ro" => ("ro-sq", "ro"),
        "sq" => ("ro-sq", "sq"),
        "lt" => ("lt-lv", "lt"),
        "lv" => ("lt-lv", "lv"),
        "ka" => ("ka-hy", "ka"),
        "hy" => ("ka-hy", "hy"),
        "kk" => ("kk-ky", "kk"),
        "ky" => ("kk-ky", "ky"),
        "uz" | "uz-latn" => ("uz", "uz-Latn"),
        "uz-cyrl" => ("uz", "uz-Cyrl"),
        "tg" => ("tg", "tg"),
        "tk" => ("tk", "tk"),
        "tt" => ("tt-ba", "tt"),
        "ba" => ("tt-ba", "ba"),
        "mn" => ("mn", "mn"),
        "my" => ("my", "my"),
        "km" => ("en-km", "km"),
        "am" => ("am", "am"),
        "be" => ("be", "be"),
        "bn" => ("bn", "bn"),
        "gu" => ("gu-bn-pa-si-or-as", "gu"),
        "pa" => ("gu-bn-pa-si-or-as", "pa"),
        "si" => ("gu-bn-pa-si-or-as", "si"),
        "or" => ("gu-bn-pa-si-or-as", "or"),
        "as" => ("gu-bn-pa-si-or-as", "as"),
        "ta" => ("ta-te-kn-ml", "ta"),
        "te" => ("ta-te-kn-ml", "te"),
        "kn" => ("ta-te-kn-ml", "kn"),
        "ml" => ("ta-te-kn-ml", "ml"),
        "ku" | "kmr" | "ku-kurmanji" => ("ku", "ku-Kurmanji"),
        "ckb" | "ku-sorani" => ("ku", "ku-Sorani"),
        other => {
            if let Some((base, _)) = other.split_once('-') {
                return route_language(base);
            }
            return None;
        }
    };
    find_pack(pack_id).map(|pack| TinyAsrRoute {
        pack,
        language_tag: tag,
    })
}

pub fn required_pack_for_language(language: &str) -> Option<&'static TinyAsrPack> {
    let route = route_language(language)?;
    (route.pack.id != TINYASR_DEFAULT_PACK).then_some(route.pack)
}

pub fn installed_path(path: &str) -> &str {
    path.strip_suffix(".gz").unwrap_or(path)
}

pub fn base_dir(paths: &LibraryPaths) -> PathBuf {
    paths.models_dir().join("speech").join(TINYASR_MODEL)
}

pub fn file_in_base(paths: &LibraryPaths, rel: &str) -> PathBuf {
    let mut path = base_dir(paths);
    for part in rel.split('/') {
        path.push(part);
    }
    path
}

pub fn vad_unpacked_path(paths: &LibraryPaths) -> PathBuf {
    file_in_base(paths, installed_path(TINYASR_VAD_FILE.path))
}

pub fn lid_unpacked_path(paths: &LibraryPaths) -> PathBuf {
    file_in_base(paths, installed_path(TINYASR_LID_FILE.path))
}

pub fn pack_unpacked_path(paths: &LibraryPaths, pack: &'static TinyAsrPack) -> PathBuf {
    file_in_base(paths, installed_path(pack.file.path))
}

pub fn pack_download(paths: &LibraryPaths, pack: &'static TinyAsrPack) -> ModelDownload {
    ModelDownload {
        url: TINYASR_ALL_HF_FILES.url(pack.file),
        sha256: pack.file.sha256.to_string(),
        size: pack.file.size,
        dest: file_in_base(paths, pack.file.path),
        archive: false,
    }
}

#[derive(Serialize, Deserialize)]
struct PackMarker {
    id: String,
    sha256: String,
}

fn pack_marker_path(paths: &LibraryPaths, pack_id: &str) -> PathBuf {
    base_dir(paths).join(format!(".tinyasr-pack-{pack_id}.json"))
}

pub fn is_pack_installed(paths: &LibraryPaths, pack: &'static TinyAsrPack) -> bool {
    let unpacked = pack_unpacked_path(paths, pack);
    if !fs::metadata(&unpacked).is_ok_and(|meta| meta.is_file() && meta.len() > 0) {
        return false;
    }
    if pack.id == TINYASR_DEFAULT_PACK
        && models::find(TINYASR_MODEL).is_some_and(|model| models::is_installed(paths, model))
    {
        return true;
    }
    fs::read(pack_marker_path(paths, pack.id))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<PackMarker>(&bytes).ok())
        .is_some_and(|marker| marker.id == pack.id && marker.sha256 == pack.file.sha256)
}

pub fn installed_packs(paths: &LibraryPaths) -> Vec<&'static TinyAsrPack> {
    TINYASR_PACKS
        .iter()
        .filter(|pack| is_pack_installed(paths, pack))
        .collect()
}

pub fn finish_pack_install(paths: &LibraryPaths, pack: &'static TinyAsrPack) -> Result<()> {
    let gz = file_in_base(paths, pack.file.path);
    if gz.is_file() {
        gunzip_in_place(&gz)?;
    }
    let unpacked = pack_unpacked_path(paths, pack);
    if !fs::metadata(&unpacked).is_ok_and(|meta| meta.is_file() && meta.len() > 0) {
        bail!(
            "{} is incomplete: missing {}",
            pack.display_name,
            unpacked.display()
        );
    }
    let marker = PackMarker {
        id: pack.id.to_string(),
        sha256: pack.file.sha256.to_string(),
    };
    fs::write(
        pack_marker_path(paths, pack.id),
        serde_json::to_vec_pretty(&marker)?,
    )
    .context("could not write the TinyASR pack marker")?;
    Ok(())
}

pub fn uninstall_pack(paths: &LibraryPaths, pack: &'static TinyAsrPack) -> Result<()> {
    let unpacked = pack_unpacked_path(paths, pack);
    if unpacked.exists() {
        fs::remove_file(&unpacked)
            .with_context(|| format!("could not delete {}", unpacked.display()))?;
    }
    let marker = pack_marker_path(paths, pack.id);
    if marker.exists() {
        fs::remove_file(&marker)
            .with_context(|| format!("could not delete {}", marker.display()))?;
    }
    Ok(())
}

pub fn gunzip_in_place(gz_path: &Path) -> Result<PathBuf> {
    if gz_path.extension().and_then(|ext| ext.to_str()) != Some("gz") {
        return Ok(gz_path.to_path_buf());
    }
    let dst = gz_path.with_extension("");
    let parent = dst
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).with_context(|| format!("could not create {}", parent.display()))?;
    let input =
        File::open(gz_path).with_context(|| format!("could not open {}", gz_path.display()))?;
    let mut decoder = GzDecoder::new(BufReader::new(input));
    let stem = dst
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("tinyasr");
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = parent.join(format!(".{stem}.gunzip-{pid}-{nanos}.tmp"));
    let copy_result = (|| -> io::Result<()> {
        let out_file = File::create(&tmp)?;
        let mut writer = BufWriter::new(out_file);
        io::copy(&mut decoder, &mut writer)?;
        writer.flush()?;
        writer
            .into_inner()
            .map_err(|err| err.into_error())?
            .sync_all()?;
        Ok(())
    })();
    if let Err(err) = copy_result {
        let _ = fs::remove_file(&tmp);
        return Err(err).with_context(|| format!("could not decompress {}", gz_path.display()));
    }
    if let Err(err) = fs::rename(&tmp, &dst) {
        let _ = fs::remove_file(&tmp);
        return Err(err).with_context(|| format!("could not place {}", dst.display()));
    }
    let _ = fs::remove_file(gz_path);
    Ok(dst)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::language::TRANSCRIPTION_LANGUAGES;
    use flate2::Compression;
    use flate2::write::GzEncoder;

    #[test]
    fn english_always_routes_to_en_ru_uk_and_never_en_es_it_pt() {
        let en = route_language("en").unwrap();
        assert_eq!(en.pack.id, "en-ru-uk");
        assert_eq!(en.language_tag, "en");
        let en_us = route_language("en-US").unwrap();
        assert_eq!(en_us.pack.id, "en-ru-uk");
        assert_eq!(en_us.language_tag, "en");
        assert!(required_pack_for_language("en").is_none());
        assert!(required_pack_for_language("ru").is_none());
        assert!(required_pack_for_language("uk").is_none());
        assert!(required_pack_for_language("auto").is_none());
    }

    #[test]
    fn south_slavic_and_montenegrin_routing_follows_eval_decisions() {
        let sr = route_language("sr").unwrap();
        assert_eq!(sr.pack.id, "bg-sr-hr-bs-sl-mk");
        assert_eq!(sr.language_tag, "sr_latn");
        let sr_cyrl = route_language("sr-Cyrl").unwrap();
        assert_eq!(sr_cyrl.language_tag, "sr");
        let cnr = route_language("cnr").unwrap();
        assert_eq!(cnr.pack.id, "bg-sr-hr-bs-sl-mk");
        assert_eq!(cnr.language_tag, "bs");
        let hr = route_language("hr").unwrap();
        assert_eq!(hr.language_tag, "hr");
        assert_eq!(
            required_pack_for_language("sr").unwrap().id,
            "bg-sr-hr-bs-sl-mk"
        );
    }

    #[test]
    fn every_picker_language_has_a_pinned_pack() {
        for (code, _) in TRANSCRIPTION_LANGUAGES {
            if code == "auto" {
                assert!(route_language(code).is_none());
                continue;
            }
            let route =
                route_language(code).unwrap_or_else(|| panic!("unmapped picker language {code}"));
            assert_eq!(route.pack.file.sha256.len(), 64, "{code}");
            assert!(route.pack.file.size > 0, "{code}");
        }
    }

    #[test]
    fn catalog_pins_are_unique_and_valid() {
        let mut ids = std::collections::HashSet::new();
        let mut paths = std::collections::HashSet::new();
        assert_eq!(TINYASR_ALL_HF_FILES.revision.len(), 40);
        assert_eq!(TINYASR_PACKS.len() + 2, TINYASR_ALL_HF_FILES.files.len());
        for file in TINYASR_ALL_HF_FILES.files {
            assert!(paths.insert(file.path), "duplicate path {}", file.path);
            assert!(file.path.ends_with(".gz"), "{}", file.path);
            assert!(file.size > 0, "{}", file.path);
            assert_eq!(file.sha256.len(), 64, "{}", file.path);
            assert!(
                file.sha256.chars().all(|c| c.is_ascii_hexdigit()),
                "{}",
                file.path
            );
        }
        for pack in TINYASR_PACKS {
            assert!(ids.insert(pack.id), "duplicate pack id {}", pack.id);
            assert!(pack.file.path.ends_with(&format!("/{}.tzf.gz", pack.id)));
            assert!(!pack.lid_candidates.is_empty(), "{}", pack.id);
            assert_eq!(
                parse_pack_virtual_id(&pack_virtual_id(pack.id)).map(|p| p.id),
                Some(pack.id)
            );
        }
    }

    #[test]
    fn finish_pack_install_gunzips_atomically_and_marks_installed() {
        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path());
        let pack = find_pack("fr-de").unwrap();
        assert!(!is_pack_installed(&paths, pack));
        let dl = pack_download(&paths, pack);
        fs::create_dir_all(dl.dest.parent().unwrap()).unwrap();
        {
            let file = File::create(&dl.dest).unwrap();
            let mut enc = GzEncoder::new(file, Compression::default());
            enc.write_all(b"synthetic-tzf-bytes").unwrap();
            enc.finish().unwrap();
        }
        finish_pack_install(&paths, pack).unwrap();
        assert!(!dl.dest.exists());
        assert!(is_pack_installed(&paths, pack));
        assert_eq!(
            fs::read(pack_unpacked_path(&paths, pack)).unwrap(),
            b"synthetic-tzf-bytes"
        );
        assert_eq!(
            installed_packs(&paths)
                .iter()
                .map(|p| p.id)
                .collect::<Vec<_>>(),
            vec!["fr-de"]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gunzip_in_place_preserves_non_utf8_parent_paths() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let dir = tempfile::tempdir().unwrap();
        let non_utf8_dir = dir.path().join(OsStr::from_bytes(b"lib-\xff-root"));
        fs::create_dir_all(&non_utf8_dir).unwrap();
        let gz = non_utf8_dir.join("en-ru-uk.tzf.gz");
        {
            let file = File::create(&gz).unwrap();
            let mut enc = GzEncoder::new(file, Compression::default());
            enc.write_all(b"non-utf8-path-payload").unwrap();
            enc.finish().unwrap();
        }
        let unpacked = gunzip_in_place(&gz).unwrap();
        assert_eq!(unpacked, non_utf8_dir.join("en-ru-uk.tzf"));
        assert!(!gz.exists());
        assert_eq!(fs::read(&unpacked).unwrap(), b"non-utf8-path-payload");
    }
}
