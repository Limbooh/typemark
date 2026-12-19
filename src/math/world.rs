//! typst 的编译环境：内嵌的数学字体、内嵌的 mitex 规范（虚拟文件）。公式里出现数学字体没有的字符
//! （中文等）时，再从系统字体里取正文字体兜底。
//!
//! 字形号只在同一份字体文件内有意义，所以 typst 与 gpui 必须用同一份字节（见 `MATH_FONT`）。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use typst::Library;
use typst::LibraryExt;
use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook, FontInfo};
use typst::utils::LazyHash;

/// 内嵌数学字体 New Computer Modern Math 的原始字节（GUST 字体许可，许可见同目录的 LICENSE 文件）。
pub const MATH_FONT: &[u8] = include_bytes!("../../assets/fonts/NewCMMath-Regular.otf");

/// mitex 规范所在的虚拟目录；主文档用 `#import "/mitex/mod.typ"` 引用。
const SPEC_DIR: &str = "/mitex";

/// mitex 规范文件：LaTeX 命令在 Typst 里的含义。
const SPEC_FILES: &[(&str, &str)] = &[
    ("mod.typ", include_str!("spec/mod.typ")),
    ("prelude.typ", include_str!("spec/prelude.typ")),
    (
        "latex/standard.typ",
        include_str!("spec/latex/standard.typ"),
    ),
];

/// 所有公式共用的编译环境：标准库、字体册、规范文件。建一次，后台线程之间共享。
pub(crate) struct Assets {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
    specs: HashMap<VirtualPath, Source>,
}

impl Assets {
    /// 只有内嵌数学字体的环境，绝大多数公式用它。
    pub(crate) fn base() -> &'static Arc<Assets> {
        static BASE: OnceLock<Arc<Assets>> = OnceLock::new();
        BASE.get_or_init(|| {
            let font =
                Font::new(Bytes::new(MATH_FONT.to_vec()), 0).expect("内嵌数学字体应当能解析");
            Arc::new(Assets::with_fonts(vec![font]))
        })
    }

    /// 在基础环境上加上能画出 `missing` 这些字符的系统字体：先找 `preferred`（应用的正文字体），
    /// 再按常见中文族名的顺序找。第一次调用会扫一遍系统字体（几百毫秒），只能放在后台线程。
    pub(crate) fn with_fallback(preferred: &str, missing: &[char]) -> Arc<Assets> {
        static CACHE: OnceLock<Mutex<HashMap<String, Arc<Assets>>>> = OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        let id = format!("{preferred}\n{}", missing.iter().collect::<String>());
        if let Some(assets) = cache.lock().unwrap().get(&id) {
            return assets.clone();
        }
        let mut fonts =
            vec![Font::new(Bytes::new(MATH_FONT.to_vec()), 0).expect("内嵌数学字体应当能解析")];
        fonts.extend(fallback_fonts(preferred, missing));
        let assets = Arc::new(Assets::with_fonts(fonts));
        cache.lock().unwrap().insert(id, assets.clone());
        assets
    }

    /// 兜底字体的族名（typst 看到的），按优先级排：主文档的字体列表照这个顺序写。
    pub(crate) fn fallback_families(&self) -> Vec<String> {
        self.fonts[1..]
            .iter()
            .map(|font| font.info().family.clone())
            .collect()
    }

    fn with_fonts(fonts: Vec<Font>) -> Assets {
        let book = FontBook::from_fonts(&fonts);
        let specs = SPEC_FILES
            .iter()
            .map(|(name, text)| {
                let path =
                    VirtualPath::new(format!("{SPEC_DIR}/{name}")).expect("规范文件路径合法");
                let id = FileId::new(RootedPath::new(VirtualRoot::Project, path.clone()));
                (path, Source::new(id, (*text).into()))
            })
            .collect();
        Assets {
            library: LazyHash::new(Library::default()),
            book: LazyHash::new(book),
            fonts,
            specs,
        }
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }
}

/// 数学字体的元数据：判断某个字符它认不认。
pub(crate) fn math_font_info() -> &'static FontInfo {
    static INFO: OnceLock<FontInfo> = OnceLock::new();
    INFO.get_or_init(|| FontInfo::new(MATH_FONT, 0).expect("内嵌数学字体应当能解析"))
}

/// 公式源码里数学字体不认的字符（中文、emoji 等），要靠系统字体显示。
pub(crate) fn missing_chars(latex: &str) -> Vec<char> {
    let coverage = &math_font_info().coverage;
    latex
        .chars()
        .filter(|c| !c.is_ascii() && !coverage.contains(*c as u32))
        .collect()
}

/// 常见的中文 / 日文 / 韩文族名，公式里出现这些文字时按这个顺序找能覆盖它们的系统字体。
const CJK_FAMILIES: &[&str] = &[
    "Noto Sans CJK SC",
    "Noto Sans SC",
    "Source Han Sans SC",
    "Noto Serif CJK SC",
    "WenQuanYi Micro Hei",
    "Droid Sans Fallback",
    "Microsoft YaHei",
    "微软雅黑",
    "PingFang SC",
    "Hiragino Sans GB",
    "SimHei",
    "Noto Sans CJK TC",
    "Noto Sans CJK JP",
    "Noto Sans CJK KR",
];

/// 从系统字体里挑出能画出 `missing` 的字体：按优先级一个个看，还没被覆盖的字符越来越少，都覆盖了就停。
fn fallback_fonts(preferred: &str, missing: &[char]) -> Vec<Font> {
    let priority = |family: &str| {
        if family == preferred {
            0
        } else {
            CJK_FAMILIES
                .iter()
                .position(|name| name.eq_ignore_ascii_case(family))
                .map_or(usize::MAX, |at| at + 1)
        }
    };
    let db = crate::mermaid::system_fontdb();
    let mut faces: Vec<(usize, &usvg::fontdb::FaceInfo)> = db
        .faces()
        .filter(|face| {
            face.families
                .iter()
                .any(|(family, _)| priority(family) != usize::MAX)
        })
        .map(|face| {
            (
                face.families
                    .iter()
                    .map(|(family, _)| priority(family))
                    .min()
                    .unwrap_or(usize::MAX),
                face,
            )
        })
        .collect();
    faces.sort_by_key(|(rank, _)| *rank);
    let mut remaining = missing.to_vec();
    let mut files: HashMap<PathBuf, Bytes> = HashMap::new();
    let mut fonts = Vec::new();
    for (_, face) in faces {
        if remaining.is_empty() {
            break;
        }
        let usvg::fontdb::Source::File(path) = &face.source else {
            continue;
        };
        // 同一个字体文件里的几个 face(简体 / 繁体 / 日文各一格)共用一份字节
        let bytes = match files.get(path) {
            Some(bytes) => bytes.clone(),
            None => match std::fs::read(path) {
                Ok(data) => {
                    let bytes = Bytes::new(data);
                    files.insert(path.clone(), bytes.clone());
                    bytes
                }
                Err(_) => continue,
            },
        };
        let Some(info) = FontInfo::new(bytes.as_slice(), face.index) else {
            continue;
        };
        if !remaining.iter().any(|c| info.coverage.contains(*c as u32)) {
            continue;
        }
        remaining.retain(|c| !info.coverage.contains(*c as u32));
        if let Some(font) = Font::new(bytes, face.index) {
            fonts.push(font);
        }
    }
    fonts
}

/// 一条公式的编译环境：共用 `assets`，只有主文档不同。
pub(crate) struct MathWorld {
    assets: Arc<Assets>,
    main: FileId,
    source: Source,
}

impl MathWorld {
    pub(crate) fn new(assets: Arc<Assets>, text: &str) -> Self {
        let main = FileId::new(RootedPath::new(
            VirtualRoot::Project,
            VirtualPath::new("formula.typ").expect("主文档路径合法"),
        ));
        Self {
            assets,
            main,
            source: Source::new(main, text.into()),
        }
    }
}

impl typst::World for MathWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.assets.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &self.assets.book
    }

    fn main(&self) -> FileId {
        self.main
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main {
            return Ok(self.source.clone());
        }
        spec(id).ok_or_else(|| missing(id))
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        self.source(id)
            .map(|source| Bytes::from_string(source.text().to_string()))
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.assets.font(index)
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        None
    }
}

fn missing(id: FileId) -> FileError {
    FileError::NotFound(PathBuf::from(id.vpath().get_with_slash()))
}

/// 内嵌的 mitex 规范文件；不是规范文件返回 None。
fn spec(id: FileId) -> Option<Source> {
    Assets::base().specs.get(id.vpath()).cloned()
}

/// 整篇文档（PDF 导出）的编译环境：规范文件与公式共用，主文档是一段给定的 Typst 源码，字体另外指定。
/// 文档里引用的文件先查内存里的资源（图片、Mermaid 图），再把它当磁盘上的绝对路径读。
pub(crate) struct DocWorld {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
    main: FileId,
    source: Source,
    assets: HashMap<String, Bytes>,
}

impl DocWorld {
    pub(crate) fn new(text: &str, fonts: Vec<Font>) -> Self {
        let main = FileId::new(RootedPath::new(
            VirtualRoot::Project,
            VirtualPath::new("document.typ").expect("主文档路径合法"),
        ));
        Self {
            library: LazyHash::new(Library::default()),
            book: LazyHash::new(FontBook::from_fonts(&fonts)),
            fonts,
            main,
            source: Source::new(main, text.into()),
            assets: HashMap::new(),
        }
    }

    /// 放一份内存里的资源，返回在 Typst 源码里引用它用的路径。
    pub(crate) fn add_asset(&mut self, name: &str, bytes: Vec<u8>) -> String {
        let path = format!("/__typemark__/{name}");
        self.assets.insert(path.clone(), Bytes::new(bytes));
        path
    }
}

impl typst::World for DocWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }

    fn main(&self) -> FileId {
        self.main
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main {
            return Ok(self.source.clone());
        }
        spec(id).ok_or_else(|| missing(id))
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        let path = id.vpath().get_with_slash();
        let path: &str = &path;
        if let Some(bytes) = self.assets.get(path) {
            return Ok(bytes.clone());
        }
        if let Some(source) = spec(id) {
            return Ok(Bytes::from_string(source.text().to_string()));
        }
        let real = PathBuf::from(path.trim_start_matches('/'));
        std::fs::read(&real).map(Bytes::new).map_err(|_| missing(id))
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        None
    }
}
