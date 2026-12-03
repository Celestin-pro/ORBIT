//! Conversion de la forme du pointeur fournie par DXGI (`GetFramePointerShape`) en image
//! BGRA à alpha « droit », prête à être dessinée par-dessus le bureau (logique pure, testée).
//!
//! Trois types (`DXGI_OUTDUPL_POINTER_SHAPE_TYPE`) :
//! - 1 monochrome : 1 bit par pixel, masque ET (moitié haute) puis masque OU exclusif
//!   (moitié basse), la hauteur annoncée est donc le double de la vraie ;
//! - 2 couleur : BGRA 32 bits, alpha valide ;
//! - 4 couleur masquée : BGRA 32 bits dont l'octet alpha est un masque (0 : remplacer,
//!   0xFF : OU exclusif avec l'écran).
//!
//! Le OU exclusif (inversion des couleurs de l'écran, curseur texte « I ») n'est pas
//! reproductible avec un simple mélange alpha : il est approché par du noir opaque bordé
//! de blanc, visible sur fond clair comme sur fond sombre.

pub const TYPE_MONOCHROME: u32 = 1;
pub const TYPE_COLOR: u32 = 2;
pub const TYPE_MASKED_COLOR: u32 = 4;

/// Image du pointeur : largeur, hauteur, pixels BGRA (alpha droit), ligne par ligne.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorImage {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// Convertit le tampon DXGI. `None` si le type est inconnu ou le tampon trop court.
pub fn convert_shape(
    kind: u32,
    width: u32,
    height: u32,
    pitch: u32,
    buf: &[u8],
) -> Option<CursorImage> {
    let (w, p) = (width as usize, pitch as usize);
    match kind {
        TYPE_COLOR | TYPE_MASKED_COLOR => {
            let h = height as usize;
            if buf.len() < p.checked_mul(h)? || p < w * 4 {
                return None;
            }
            let mut out = vec![0u8; w * h * 4];
            for y in 0..h {
                for x in 0..w {
                    let s = &buf[y * p + x * 4..y * p + x * 4 + 4];
                    let d = &mut out[(y * w + x) * 4..(y * w + x) * 4 + 4];
                    if kind == TYPE_COLOR {
                        d.copy_from_slice(s);
                    } else if s[3] == 0 {
                        // Masque 0 : la couleur remplace l'écran.
                        d.copy_from_slice(&[s[0], s[1], s[2], 0xFF]);
                    } else if s[0] | s[1] | s[2] != 0 {
                        // OU exclusif avec une couleur non nulle : approché par du noir.
                        d.copy_from_slice(&[0, 0, 0, 0xFF]);
                    }
                    // Sinon (OU exclusif avec 0) : transparent.
                }
            }
            Some(CursorImage { width, height, bgra: out })
        }
        TYPE_MONOCHROME => {
            let h = (height / 2) as usize;
            if buf.len() < p.checked_mul(h * 2)? || p * 8 < w {
                return None;
            }
            let bit = |ligne: usize, x: usize| buf[ligne * p + x / 8] & (0x80 >> (x % 8)) != 0;
            let mut out = vec![0u8; w * h * 4];
            for y in 0..h {
                for x in 0..w {
                    let et = bit(y, x);
                    let ou_x = bit(y + h, x);
                    let d = &mut out[(y * w + x) * 4..(y * w + x) * 4 + 4];
                    match (et, ou_x) {
                        (false, false) => d.copy_from_slice(&[0, 0, 0, 0xFF]),
                        (false, true) => d.copy_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]),
                        (true, false) => {} // transparent
                        (true, true) => d.copy_from_slice(&[0, 0, 0, 0xFF]), // inversion
                    }
                }
            }
            add_outline(&mut out, w, h);
            Some(CursorImage { width, height: h as u32, bgra: out })
        }
        _ => None,
    }
}

/// Ajoute un contour blanc autour des pixels noirs opaques (curseur texte « I » visible
/// sur fond sombre).
fn add_outline(img: &mut [u8], w: usize, h: usize) {
    let opaque_noir = |img: &[u8], x: usize, y: usize| {
        let i = (y * w + x) * 4;
        img[i + 3] == 0xFF && img[i] == 0 && img[i + 1] == 0 && img[i + 2] == 0
    };
    let mut contour = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if img[(y * w + x) * 4 + 3] != 0 {
                continue;
            }
            let voisin = [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)].iter().any(|(dx, dy)| {
                let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                nx >= 0
                    && ny >= 0
                    && (nx as usize) < w
                    && (ny as usize) < h
                    && opaque_noir(img, nx as usize, ny as usize)
            });
            if voisin {
                contour.push((y * w + x) * 4);
            }
        }
    }
    for i in contour {
        img[i..i + 4].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn couleur_copiee_telle_quelle() {
        let buf = [1, 2, 3, 4, 5, 6, 7, 8];
        let img = convert_shape(TYPE_COLOR, 2, 1, 8, &buf).unwrap();
        assert_eq!(img.bgra, buf);
    }

    #[test]
    fn couleur_masquee() {
        // remplacer (masque 0), OU exclusif noir (transparent), OU exclusif coloré (noir).
        let buf = [10, 20, 30, 0, 0, 0, 0, 0xFF, 9, 9, 9, 0xFF];
        let img = convert_shape(TYPE_MASKED_COLOR, 3, 1, 12, &buf).unwrap();
        assert_eq!(img.bgra, [10, 20, 30, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0xFF]);
    }

    #[test]
    fn monochrome() {
        // 4x1 pixels, pas de 1 octet : ET = 1100, OU-X = 0110 (bits de poids fort d'abord).
        let buf = [0b1100_0000, 0b0110_0000];
        let img = convert_shape(TYPE_MONOCHROME, 4, 2, 1, &buf).unwrap();
        assert_eq!(img.height, 1);
        let px: Vec<&[u8]> = img.bgra.chunks(4).collect();
        assert_eq!(px[0], [0xFF, 0xFF, 0xFF, 0xFF]); // ET 1, OU-X 0 : transparent → contour
        assert_eq!(px[1], [0, 0, 0, 0xFF]); // ET 1, OU-X 1 : inversion → noir
        assert_eq!(px[2], [0xFF, 0xFF, 0xFF, 0xFF]); // ET 0, OU-X 1 : blanc
        assert_eq!(px[3], [0, 0, 0, 0xFF]); // ET 0, OU-X 0 : noir
    }

    #[test]
    fn tampons_invalides() {
        assert!(convert_shape(TYPE_COLOR, 2, 2, 8, &[0; 8]).is_none());
        assert!(convert_shape(TYPE_MONOCHROME, 16, 2, 1, &[0; 2]).is_none());
        assert!(convert_shape(3, 1, 1, 4, &[0; 4]).is_none());
    }
}
