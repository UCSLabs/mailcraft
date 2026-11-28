// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! MiniSBD weights paired with a requested translation pack. No model is downloaded at inference.

use super::Language;

pub(super) struct Splitter {
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

pub(super) fn for_source(language: Language) -> Splitter {
    match language {
        Language::En => Splitter {
            url: "https://github.com/LibreTranslate/MiniSBD/releases/download/v0.0.1/en.onnx",
            bytes: 188043,
            sha256: "6fa9f3a3b201687bd43e329b2b0736789efc97b37883b5b759b31988dca9f353",
        },
        Language::Zh => Splitter {
            url: "https://github.com/LibreTranslate/MiniSBD/releases/download/v0.0.1/zh-hans.onnx",
            bytes: 616442,
            sha256: "b2a6e45ebb43df44ac3c8e4100ea1cb30ec8319c5698b678ed3f203e5edc5d0e",
        },
        Language::Cs => Splitter {
            url: "https://github.com/LibreTranslate/MiniSBD/releases/download/v0.0.1/cs.onnx",
            bytes: 183759,
            sha256: "e7f118124fed59b3d07203c030dc3b3ff676882531a633364da22fbf78c95f10",
        },
        Language::Nl => Splitter {
            url: "https://github.com/LibreTranslate/MiniSBD/releases/download/v0.0.1/nl.onnx",
            bytes: 181569,
            sha256: "b04ea4f625abd5ee3097f1a54490dc95bca0a6ef1920c38c1239784e6892aaf7",
        },
        Language::Fr => Splitter {
            url: "https://github.com/LibreTranslate/MiniSBD/releases/download/v0.0.1/fr.onnx",
            bytes: 193461,
            sha256: "f9392ffd67104d9d633c9254e5095048ce64da6a04212d3dc02940425f8c3af4",
        },
        Language::De => Splitter {
            url: "https://github.com/LibreTranslate/MiniSBD/releases/download/v0.0.1/de.onnx",
            bytes: 189791,
            sha256: "00320fe47a79269bf4a85b4e3aa9a4b367fcc2528af23aa41cbad0203b35d1e7",
        },
        Language::He => Splitter {
            url: "https://github.com/LibreTranslate/MiniSBD/releases/download/v0.0.1/he.onnx",
            bytes: 184715,
            sha256: "33f23c01c140dad455a74159bf4288e0e429d57335fecf3594f5f4653173b9a0",
        },
        Language::Hu => Splitter {
            url: "https://github.com/LibreTranslate/MiniSBD/releases/download/v0.0.1/hu.onnx",
            bytes: 177603,
            sha256: "bb654e8c296c820b11add875f69e240a8e2b3024a201cf7194089d78e9618c28",
        },
        Language::It => Splitter {
            url: "https://github.com/LibreTranslate/MiniSBD/releases/download/v0.0.1/it.onnx",
            bytes: 182756,
            sha256: "ada440b5097f2099a6e9cf0673674805f8f95236a02910466c54f6afd8dd218f",
        },
        Language::Ja => Splitter {
            url: "https://github.com/LibreTranslate/MiniSBD/releases/download/v0.0.1/ja.onnx",
            bytes: 698618,
            sha256: "5ef874606b0afe24cc799b737ba1d9c09259e80ddee7646fc557a8f9e0e1017c",
        },
        Language::Pl => Splitter {
            url: "https://github.com/LibreTranslate/MiniSBD/releases/download/v0.0.1/pl.onnx",
            bytes: 183035,
            sha256: "884e77a008668f67df61e44836ade2ef16764a0ff922d3b7b30c3249c5896fcc",
        },
        Language::Ro => Splitter {
            url: "https://github.com/LibreTranslate/MiniSBD/releases/download/v0.0.1/ro.onnx",
            bytes: 180275,
            sha256: "c7fdd00e0d663134fcfc768f7664407c4c775ebf04b33f7fe1b0431be5e14ca0",
        },
        Language::Sl => Splitter {
            url: "https://github.com/LibreTranslate/MiniSBD/releases/download/v0.0.1/sl.onnx",
            bytes: 179743,
            sha256: "d40c20286b7883147b2f4c53e65bc8405a3bb28e0c17d8eed9f7ea64ae979e64",
        },
        Language::Es => Splitter {
            url: "https://github.com/LibreTranslate/MiniSBD/releases/download/v0.0.1/es.onnx",
            bytes: 193234,
            sha256: "9774dd5ed1bd2d0566fa8d12ee59fd1d2c57b97127d004e03aa2b7b1cc6b2652",
        },
    }
}
