//! Pure-Rust deterministic SVG -> PNG CPU rasterizer (`resvg` / `tiny-skia`, `D20`).
//!
//! Zero Vulkan/GL driver requirement: runs identically on headless Linux CI runners, laptops, and
//! ARM64 nodes, caching system monospace font discovery once per process (`D6` sacred stdout).

use anyhow::{Context, anyhow};
use resvg::{tiny_skia, usvg};
use std::sync::OnceLock;

static FONT_RESOLVER: OnceLock<usvg::FontdbResolver> = OnceLock::new();

fn shared_font_resolver() -> &'static usvg::FontdbResolver {
    FONT_RESOLVER.get_or_init(|| {
        usvg::FontdbResolver::new(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            db.set_monospace_family("DejaVu Sans Mono");
            db
        })
    })
}

/// Rasterizes a self-contained SVG string into deterministic RGBA PNG bytes.
pub fn render_svg_to_png(svg_markup: &str) -> anyhow::Result<Vec<u8>> {
    let opt = usvg::Options {
        font_family: "DejaVu Sans Mono".to_string(),
        ..usvg::Options::default()
    };
    let resolvers = usvg::Resolvers {
        font: shared_font_resolver(),
        ..usvg::Resolvers::default()
    };

    let tree = usvg::Tree::from_str(svg_markup, &opt, &resolvers)
        .map_err(|e| anyhow!("usvg failed parsing Observatory SVG: {e}"))?;
    let size = tree.size().to_int_size();
    let mut pixmap = tiny_skia::Pixmap::new(size.width(), size.height()).ok_or_else(|| {
        anyhow!(
            "failed allocating {}x{} Pixmap",
            size.width(),
            size.height()
        )
    })?;

    resvg::render(&tree, tiny_skia::Transform::default(), &mut pixmap.as_mut());
    pixmap
        .encode_png()
        .context("failed encoding Observatory Pixmap to PNG")
}
