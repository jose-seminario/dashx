use std::fs;
use std::path::Path;

use tiny_skia::{IntSize, Pixmap};

pub enum LoadedAsset {
    Raster(Pixmap),
    Svg(Box<resvg::usvg::Tree>),
}

impl LoadedAsset {
    pub fn from_path(path: &Path) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|e| format!("No se pudo leer {}: {e}", path.display()))?;
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        if ext == "svg" || ext == "svgz" {
            let opt = resvg::usvg::Options::default();
            let resolvers = resvg::usvg::Resolvers::default();
            let tree = resvg::usvg::Tree::from_data(&bytes, &opt, &resolvers)
                .map_err(|e| format!("SVG inválido: {e}"))?;
            return Ok(Self::Svg(Box::new(tree)));
        }

        let img = image::load_from_memory(&bytes)
            .map_err(|e| format!("Imagen inválida: {e}"))?
            .to_rgba8();
        let (w, h) = img.dimensions();
        let size = IntSize::from_wh(w, h).ok_or_else(|| "Dimensiones de imagen inválidas".to_string())?;
        let mut pixmap = Pixmap::new(size.width(), size.height())
            .ok_or_else(|| "No se pudo reservar Pixmap".to_string())?;

        // Convert straight RGBA to premultiplied RGBA for tiny-skia
        for (dst, src) in pixmap
            .data_mut()
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(img.as_raw().as_chunks::<4>().0.iter())
        {
            let a = src[3] as u16;
            dst[0] = ((src[0] as u16 * a + 127) / 255) as u8;
            dst[1] = ((src[1] as u16 * a + 127) / 255) as u8;
            dst[2] = ((src[2] as u16 * a + 127) / 255) as u8;
            dst[3] = src[3];
        }
        Ok(Self::Raster(pixmap))
    }
}
