use harfrust::Font;
use pmd_parser::{Document, Error};
use pmd_style::{Style, Stylesheet};

/// One embedded font face, with the metrics layout needs in font units.
pub(crate) struct Face {
    /// The id of the asset the face is read from.
    pub asset: String,
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    pub font: Font,
    pub units_per_em: i64,
    /// Height above the baseline, from `hhea`.
    pub ascent: i64,
    /// Depth below the baseline, from `hhea`, as a positive number.
    pub descent: i64,
    /// Top of the underline above the baseline (usually negative), and its thickness.
    pub underline: (i64, i64),
    /// Top of the line through text above the baseline, and its thickness.
    pub strike: (i64, i64),
}

/// The faces a document embeds, in the order its style declares them.
pub struct Fonts {
    pub(crate) faces: Vec<Face>,
}

type Problem = (&'static str, String);

/// Reads the face that the font asset `id` holds. `line` is where the
/// document names the asset.
fn face(doc: &Document<'_>, id: &str, line: usize) -> Result<Face, Error> {
    let bad = |message: String| Error::new(line, "bad-font", message);
    let asset = doc.asset(id).ok_or_else(|| {
        let message = format!("no asset has the id `{id}`");
        Error::new(line, "unknown-asset", message)
    })?;
    if !matches!(asset.media_type, "font/ttf" | "font/otf") {
        return Err(bad(format!(
            "asset `{}` is `{}`, not `font/ttf` or `font/otf`",
            asset.id, asset.media_type
        )));
    }
    let font = Font::new(asset.bytes()?, 0).ok_or_else(|| {
        bad(format!(
            "asset `{}` is not a font this version can read",
            asset.id
        ))
    })?;
    if !font.axes().is_empty() {
        return Err(bad(format!(
            "asset `{}` is a variable font; embed one fixed style",
            asset.id
        )));
    }
    let hhea = font
        .metrics()
        .hhea_line
        .ok_or_else(|| bad(format!("asset `{}` has no `hhea` table", asset.id)))?;
    let underline = font.style_metrics().underline.unwrap_or_default();
    let strike = font.style_metrics().strike_through.unwrap_or_default();
    Ok(Face {
        asset: id.to_string(),
        family: String::new(),
        weight: 400,
        italic: false,
        units_per_em: i64::from(font.units_per_em()),
        ascent: hhea.ascender.to_i64(),
        descent: -hhea.descender.to_i64(),
        underline: (underline.position.to_i64(), underline.thickness.to_i64()),
        strike: (strike.position.to_i64(), strike.thickness.to_i64()),
        font,
    })
}

impl Fonts {
    pub(crate) fn load(doc: &Document<'_>, sheet: &Stylesheet) -> Result<Self, Error> {
        let mut faces = Vec::new();
        for decl in &sheet.fonts {
            faces.push(Face {
                family: decl.family.clone(),
                weight: decl.weight,
                italic: decl.italic,
                ..face(doc, &decl.asset, decl.line)?
            });
        }
        Ok(Fonts { faces })
    }

    /// The faces of a layout section, which names each by its asset. `line`
    /// is the line of the first of them.
    pub(crate) fn of_assets<'a>(
        doc: &Document<'_>,
        assets: impl Iterator<Item = &'a str>,
        line: usize,
    ) -> Result<Self, Error> {
        let faces = assets
            .enumerate()
            .map(|(index, id)| face(doc, id, line + index));
        Ok(Fonts {
            faces: faces.collect::<Result<_, _>>()?,
        })
    }

    /// The faces that match a style exactly, one per listed family, in order of preference.
    pub(crate) fn candidates(&self, style: &Style) -> Vec<usize> {
        style
            .font_family
            .iter()
            .filter_map(|family| {
                self.faces.iter().position(|face| {
                    face.family == *family
                        && face.weight == style.font_weight
                        && face.italic == style.italic
                })
            })
            .collect()
    }

    /// The first candidate face with a glyph for `ch`.
    pub(crate) fn for_char(
        &self,
        candidates: &[usize],
        style: &Style,
        ch: char,
    ) -> Result<usize, Problem> {
        if candidates.is_empty() {
            let slant = if style.italic { " italic" } else { "" };
            let families = if style.font_family.is_empty() {
                "no `font-family` is set".to_string()
            } else {
                format!("`font-family` is {}", style.font_family.join(", "))
            };
            return Err((
                "no-font",
                format!(
                    "no embedded face at weight {}{slant}: {families}",
                    style.font_weight
                ),
            ));
        }
        candidates
            .iter()
            .copied()
            .find(|&i| self.faces[i].font.charmap().map_unicode(ch).is_some())
            .ok_or_else(|| {
                (
                    "missing-glyph",
                    format!(
                        "no embedded font has a glyph for `{ch}` (U+{:04X})",
                        u32::from(ch)
                    ),
                )
            })
    }
}
