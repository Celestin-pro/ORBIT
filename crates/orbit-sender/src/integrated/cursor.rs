//! Dessin du pointeur de la souris sur l'image capturée.
//!
//! La duplication de bureau DXGI fournit l'image **sans** le pointeur (sa forme et sa position
//! arrivent à part). On compose donc, sur le GPU : copie propre de la capture → texture
//! composée → quad du pointeur par-dessus (mélange alpha). La copie propre est gardée pour
//! que les images réencodées n'accumulent pas de traînées.

use anyhow::{Context, anyhow};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, ID3DBlob};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_BLEND_DESC, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE,
    D3D11_BLEND_OP_ADD, D3D11_BLEND_SRC_ALPHA, D3D11_COLOR_WRITE_ENABLE_ALL,
    D3D11_COMPARISON_NEVER, D3D11_FILTER_MIN_MAG_MIP_POINT, D3D11_RENDER_TARGET_BLEND_DESC,
    D3D11_SAMPLER_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_IMMUTABLE, D3D11_VIEWPORT, ID3D11BlendState, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D,
    ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::core::{PCSTR, s};

use super::capture::Gpu;
use super::cursor_shape::CursorImage;

const SHADERS: &str = r#"
struct V { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
// Quad plein « viewport » en bande de 2 triangles : le viewport place et dimensionne le
// pointeur, en pixels.
V vs_curseur(uint id : SV_VertexID) {
    float2 t = float2(id & 1, id >> 1);
    V o;
    o.pos = float4(t.x * 2 - 1, 1 - t.y * 2, 0, 1);
    o.uv = t;
    return o;
}
Texture2D tx : register(t0);
SamplerState sm : register(s0);
float4 ps_curseur(V i) : SV_Target { return tx.Sample(sm, i.uv); }
"#;

/// Pointeur courant : position (coin haut-gauche, pixels de l'écran), visibilité, forme.
#[derive(Default)]
pub struct PointerState {
    pub x: i32,
    pub y: i32,
    pub visible: bool,
    /// Nouvelle forme à téléverser.
    pub new_shape: Option<CursorImage>,
}

struct Forme {
    srv: ID3D11ShaderResourceView,
    width: u32,
    height: u32,
}

pub struct CursorPainter {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    blend: ID3D11BlendState,
    forme: Option<Forme>,
    /// Texture composée (capture + pointeur) et sa vue de rendu, par génération de capture.
    composee: Option<(u64, ID3D11Texture2D, ID3D11RenderTargetView)>,
}

impl CursorPainter {
    pub fn new(gpu: &Gpu) -> anyhow::Result<Self> {
        let vs_code = compiler(s!("vs_curseur"), s!("vs_5_0"))?;
        let ps_code = compiler(s!("ps_curseur"), s!("ps_5_0"))?;
        let mut vs = None;
        let mut ps = None;
        // SAFETY: bytecode issu de D3DCompile, vivant pendant l'appel ; sorties locales.
        unsafe {
            gpu.device.CreateVertexShader(octets(&vs_code), None, Some(&mut vs))?;
            gpu.device.CreatePixelShader(octets(&ps_code), None, Some(&mut ps))?;
        }
        let sampler_desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_POINT,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        let mut sampler = None;
        // SAFETY: description locale valide, sortie locale.
        unsafe { gpu.device.CreateSamplerState(&sampler_desc, Some(&mut sampler))? };
        let mut blend_desc = D3D11_BLEND_DESC::default();
        blend_desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_SRC_ALPHA,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let mut blend = None;
        // SAFETY: description locale valide, sortie locale.
        unsafe { gpu.device.CreateBlendState(&blend_desc, Some(&mut blend))? };
        Ok(CursorPainter {
            vs: vs.context("vertex shader")?,
            ps: ps.context("pixel shader")?,
            sampler: sampler.context("sampler")?,
            blend: blend.context("blend state")?,
            forme: None,
            composee: None,
        })
    }

    /// Téléverse une nouvelle forme de pointeur (données du pointeur, pas de l'image vidéo).
    pub fn set_shape(&mut self, gpu: &Gpu, img: &CursorImage) -> anyhow::Result<()> {
        if img.width == 0 || img.height == 0 {
            self.forme = None;
            return Ok(());
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: img.width,
            Height: img.height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: img.bgra.as_ptr().cast(),
            SysMemPitch: img.width * 4,
            SysMemSlicePitch: 0,
        };
        let mut t = None;
        let mut srv = None;
        // SAFETY: `img.bgra` fait largeur × hauteur × 4 octets (garanti par convert_shape) et
        // vit pendant l'appel ; sorties locales.
        unsafe {
            gpu.device.CreateTexture2D(&desc, Some(&data), Some(&mut t))?;
            let t = t.context("texture du pointeur")?;
            gpu.device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
        }
        self.forme = Some(Forme {
            srv: srv.context("vue du pointeur")?,
            width: img.width,
            height: img.height,
        });
        Ok(())
    }

    /// Renvoie une texture « capture + pointeur », ou `None` si le pointeur est invisible
    /// (la capture propre sert alors directement).
    pub fn compose(
        &mut self,
        gpu: &Gpu,
        capture: &ID3D11Texture2D,
        size: (u32, u32),
        generation: u64,
        p: &PointerState,
    ) -> anyhow::Result<Option<ID3D11Texture2D>> {
        let Some(forme) = &self.forme else { return Ok(None) };
        let dehors = p.x >= size.0 as i32
            || p.y >= size.1 as i32
            || p.x + forme.width as i32 <= 0
            || p.y + forme.height as i32 <= 0;
        if !p.visible || dehors {
            return Ok(None);
        }
        if self.composee.as_ref().is_none_or(|(g, _, _)| *g != generation) {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            // SAFETY: texture valide, tampon local.
            unsafe { capture.GetDesc(&mut desc) };
            let mut t = None;
            let mut rtv = None;
            // SAFETY: même description que la capture (rendu + lecture), sorties locales.
            unsafe {
                gpu.device.CreateTexture2D(&desc, None, Some(&mut t))?;
                let t = t.as_ref().context("texture composée")?;
                gpu.device.CreateRenderTargetView(t, None, Some(&mut rtv))?;
            }
            self.composee = Some((
                generation,
                t.context("texture composée")?,
                rtv.context("vue de rendu composée")?,
            ));
        }
        let Some((_, composee, rtv)) = &self.composee else {
            return Err(anyhow!("texture composée absente"));
        };
        let vp = D3D11_VIEWPORT {
            TopLeftX: p.x as f32,
            TopLeftY: p.y as f32,
            Width: forme.width as f32,
            Height: forme.height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let ctx = &gpu.context;
        // SAFETY: toutes les ressources sont valides et créées sur ce device ; ce contexte
        // n'est utilisé que par ce thread (FFmpeg/NVENC ne touche pas à l'état du pipeline).
        unsafe {
            ctx.CopyResource(composee, capture);
            ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            ctx.OMSetBlendState(&self.blend, None, 0xFFFF_FFFF);
            ctx.RSSetViewports(Some(&[vp]));
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            ctx.PSSetShaderResources(0, Some(&[Some(forme.srv.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            ctx.Draw(4, 0);
            // Détache la cible : le processeur vidéo va lire cette texture.
            ctx.OMSetRenderTargets(None, None);
            ctx.PSSetShaderResources(0, Some(&[None]));
        }
        Ok(Some(composee.clone()))
    }
}

fn compiler(entree: PCSTR, cible: PCSTR) -> anyhow::Result<ID3DBlob> {
    let mut code = None;
    let mut erreurs: Option<ID3DBlob> = None;
    // SAFETY: source vivante pendant l'appel, taille exacte ; sorties locales.
    let r = unsafe {
        D3DCompile(
            SHADERS.as_ptr().cast(),
            SHADERS.len(),
            s!("curseur.hlsl"),
            None,
            None,
            entree,
            cible,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut erreurs),
        )
    };
    if let Err(e) = r {
        let msg = erreurs
            .as_ref()
            .map(|b| String::from_utf8_lossy(octets(b)).into_owned())
            .unwrap_or_else(|| e.to_string());
        return Err(anyhow!("shader du pointeur : {msg}"));
    }
    code.context("D3DCompile sans bytecode")
}

fn octets(b: &ID3DBlob) -> &[u8] {
    // SAFETY: le blob possède GetBufferSize() octets à GetBufferPointer(), valides tant qu'il
    // vit (durée de l'emprunt).
    unsafe { std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize()) }
}
