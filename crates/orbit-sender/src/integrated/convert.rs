//! Conversion BGRA → NV12 (BT.709, plage limitée) et mise à l'échelle sur le GPU, par le
//! processeur vidéo Direct3D 11 (le même bloc matériel que `scale_d3d11` de FFmpeg).
//!
//! Remplace `hwdownload,format=bgra,scale=…,format=nv12` du moteur ffmpeg, qui faisait tout
//! cela sur le CPU et plafonnait à ~20 i/s sous la charge d'un jeu.

use std::collections::HashMap;
use std::mem::ManuallyDrop;

use anyhow::{Context, anyhow};
use windows::Win32::Foundation::TRUE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_TEX2D_ARRAY_VPOV, D3D11_TEX2D_VPIV, D3D11_TEX2D_VPOV,
    D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, D3D11_VIDEO_PROCESSOR_COLOR_SPACE,
    D3D11_VIDEO_PROCESSOR_CONTENT_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_STREAM,
    D3D11_VIDEO_USAGE_OPTIMAL_SPEED, D3D11_VPIV_DIMENSION_TEXTURE2D,
    D3D11_VPOV_DIMENSION_TEXTURE2D, D3D11_VPOV_DIMENSION_TEXTURE2DARRAY, ID3D11Texture2D,
    ID3D11VideoContext, ID3D11VideoContext1, ID3D11VideoDevice, ID3D11VideoProcessor,
    ID3D11VideoProcessorEnumerator, ID3D11VideoProcessorInputView, ID3D11VideoProcessorOutputView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
    DXGI_RATIONAL,
};
use windows::core::Interface;

use super::capture::Gpu;

/// Espace de couleurs de sortie pour l'ancienne interface (champs de bits de
/// `D3D11_VIDEO_PROCESSOR_COLOR_SPACE`) : Usage 0, RGB_Range 0, YCbCr_Matrix 1 (BT.709, bit 2),
/// Nominal_Range 1 (16-235, bits 4-5).
const SORTIE_BT709_LIMITEE: u32 = (1 << 2) | (1 << 4);

/// Processeur vidéo pour une taille d'entrée et une taille de sortie.
struct Etat {
    in_size: (u32, u32),
    out_size: (u32, u32),
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    /// Vues d'entrée de la génération de capture courante, par texture (capture propre ou
    /// capture + pointeur) ; la texture est gardée pour que son adresse reste unique.
    inputs: Vec<(u64, ID3D11Texture2D, ID3D11VideoProcessorInputView)>,
    /// Vues de sortie par (texture, tranche) ; la texture est gardée pour que son adresse
    /// ne puisse pas être réutilisée par une autre.
    outputs: HashMap<(usize, u32), (ID3D11Texture2D, ID3D11VideoProcessorOutputView)>,
}

/// Image d'entrée (BGRA) : la texture de capture.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub texture: &'a ID3D11Texture2D,
    pub size: (u32, u32),
    /// Change quand la texture de capture est recréée (vues d'entrée à refaire).
    pub generation: u64,
}

/// Surface de sortie (NV12) : une texture du pool de l'encodeur, ou une tranche de tableau.
#[derive(Clone, Copy)]
pub struct Destination<'a> {
    pub texture: &'a ID3D11Texture2D,
    pub index: u32,
    pub size: (u32, u32),
    pub is_array: bool,
}

pub struct GpuConverter {
    vdev: ID3D11VideoDevice,
    vctx: ID3D11VideoContext,
    fps: u32,
    etat: Option<Etat>,
}

impl GpuConverter {
    pub fn new(gpu: &Gpu, fps: u32) -> anyhow::Result<Self> {
        let vdev: ID3D11VideoDevice =
            gpu.device.cast().context("ID3D11VideoDevice (processeur vidéo indisponible)")?;
        let vctx: ID3D11VideoContext = gpu.context.cast().context("ID3D11VideoContext")?;
        Ok(GpuConverter { vdev, vctx, fps, etat: None })
    }

    /// Convertit l'image BGRA `src` vers la surface NV12 `dst`.
    pub fn convert(&mut self, src: &Source<'_>, dst: &Destination<'_>) -> anyhow::Result<()> {
        let Source { texture: input, size: in_size, generation } = *src;
        let Destination {
            texture: output,
            index: out_index,
            size: out_size,
            is_array: out_is_array,
        } = *dst;
        if self.etat.as_ref().is_none_or(|e| e.in_size != in_size || e.out_size != out_size) {
            self.etat = None;
            self.etat = Some(self.creer(in_size, out_size)?);
        }
        let Some(etat) = self.etat.as_mut() else {
            return Err(anyhow!("processeur vidéo absent"));
        };

        etat.inputs.retain(|(g, _, _)| *g == generation);
        if !etat.inputs.iter().any(|(_, t, _)| t == input) {
            let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: 0 },
                },
            };
            let mut vue = None;
            // SAFETY: texture et énumérateur valides, description locale, sortie locale.
            unsafe {
                self.vdev.CreateVideoProcessorInputView(
                    input,
                    &etat.enumerator,
                    &desc,
                    Some(&mut vue),
                )
            }
            .context("vue d'entrée du processeur vidéo")?;
            etat.inputs.push((generation, input.clone(), vue.context("vue d'entrée absente")?));
        }

        let cle = (output.as_raw() as usize, out_index);
        if !etat.outputs.contains_key(&cle) {
            let desc = if out_is_array {
                D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2DARRAY,
                    Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                        Texture2DArray: D3D11_TEX2D_ARRAY_VPOV {
                            MipSlice: 0,
                            FirstArraySlice: out_index,
                            ArraySize: 1,
                        },
                    },
                }
            } else {
                D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                    },
                }
            };
            let mut vue = None;
            // SAFETY: texture et énumérateur valides, description locale, sortie locale.
            unsafe {
                self.vdev.CreateVideoProcessorOutputView(
                    output,
                    &etat.enumerator,
                    &desc,
                    Some(&mut vue),
                )
            }
            .context("vue de sortie du processeur vidéo (texture NV12 de l'encodeur)")?;
            etat.outputs.insert(cle, (output.clone(), vue.context("vue de sortie absente")?));
        }
        let (Some((_, _, vue_entree)), Some((_, vue_sortie))) =
            (etat.inputs.iter().find(|(_, t, _)| t == input), etat.outputs.get(&cle))
        else {
            return Err(anyhow!("vues du processeur vidéo absentes"));
        };

        let flux = [D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: TRUE,
            pInputSurface: ManuallyDrop::new(Some(vue_entree.clone())),
            ..Default::default()
        }];
        // SAFETY: processeur et vues valides, créés sur ce device ; un seul flux.
        let r = unsafe { self.vctx.VideoProcessorBlt(&etat.processor, vue_sortie, 0, &flux) };
        // La structure garde une référence COM dans un ManuallyDrop : on la relâche.
        let [mut f] = flux;
        // SAFETY: `f.pInputSurface` n'est plus utilisé après ce point.
        unsafe { ManuallyDrop::drop(&mut f.pInputSurface) };
        r.context("VideoProcessorBlt (conversion NV12)")
    }

    fn creer(&self, in_size: (u32, u32), out_size: (u32, u32)) -> anyhow::Result<Etat> {
        let fps = DXGI_RATIONAL { Numerator: self.fps, Denominator: 1 };
        let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: fps,
            InputWidth: in_size.0,
            InputHeight: in_size.1,
            OutputFrameRate: fps,
            OutputWidth: out_size.0,
            OutputHeight: out_size.1,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        // SAFETY: description locale valide.
        let enumerator = unsafe { self.vdev.CreateVideoProcessorEnumerator(&desc) }
            .context("CreateVideoProcessorEnumerator")?;
        // SAFETY: énumérateur valide ; l'index 0 (pas de conversion de cadence) existe toujours.
        let processor = unsafe { self.vdev.CreateVideoProcessor(&enumerator, 0) }
            .context("CreateVideoProcessor")?;

        // SAFETY: processeur valide, flux 0 existant.
        unsafe {
            self.vctx.VideoProcessorSetStreamFrameFormat(
                &processor,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
            // Pas de « retouche » automatique du pilote (netteté, contraste…).
            self.vctx.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
        }
        // Entrée : RGB plein 0-255 ; sortie : YCbCr BT.709 16-235, ce qu'attend le player.
        if let Ok(vctx1) = self.vctx.cast::<ID3D11VideoContext1>() {
            // SAFETY: processeur valide, flux 0 existant.
            unsafe {
                vctx1.VideoProcessorSetStreamColorSpace1(
                    &processor,
                    0,
                    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
                );
                vctx1.VideoProcessorSetOutputColorSpace1(
                    &processor,
                    DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
                );
            }
        } else {
            let entree = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 };
            let sortie = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: SORTIE_BT709_LIMITEE };
            // SAFETY: processeur valide, structures locales.
            unsafe {
                self.vctx.VideoProcessorSetStreamColorSpace(&processor, 0, &entree);
                self.vctx.VideoProcessorSetOutputColorSpace(&processor, &sortie);
            }
        }
        log::info!(
            "processeur vidéo : {}x{} BGRA → {}x{} NV12 (BT.709 limitée)",
            in_size.0,
            in_size.1,
            out_size.0,
            out_size.1
        );
        Ok(Etat {
            in_size,
            out_size,
            enumerator,
            processor,
            inputs: Vec::new(),
            outputs: HashMap::new(),
        })
    }
}
