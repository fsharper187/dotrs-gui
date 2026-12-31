use alloc::vec::Vec;

use dotrs_gpu::{
    BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindGroupLayoutId, BindingFlags,
    BlendComponent, BlendFactor, BlendOperation, BlendState, ColorTargetState, ColorWriteMask,
    CompareFunction, DepthStencilState, DescriptorType, Device, FragmentState,
    PipelineCacheDescriptor, PipelineCacheId, PipelineCacheLoadStatus, PrimitiveState,
    PrimitiveTopology, RenderPipelineDescriptor, RenderPipelineId, ShaderModuleId, ShaderStage,
    TextureFormat, VertexState,
};

use super::shader_abi::GPU_PUSH_CONSTANTS_SIZE;
use super::shader_media::{
    build_glyph_r8_frag_spirv, build_glyph_subpixel_frag_spirv, build_textured_quad_frag_spirv,
};
use super::shader_prim::{
    build_gui_vertex_spirv, build_opaque_solid_frag_spirv, build_translucent_prim_frag_spirv,
};
use crate::error::GuiResult;

/// Premultiplied Alpha 合成（`src * 1 + dst * (1 - src.a)`）。
pub const PREMUL_OVER_BLEND: BlendState = BlendState {
    color: BlendComponent {
        src_factor: BlendFactor::One,
        dst_factor: BlendFactor::OneMinusSrcAlpha,
        operation: BlendOperation::Add,
    },
    alpha: BlendComponent {
        src_factor: BlendFactor::One,
        dst_factor: BlendFactor::OneMinusSrcAlpha,
        operation: BlendOperation::Add,
    },
};

/// ターゲットカラーフォーマット単位の PSO セット。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormatPipelines {
    pub format: TextureFormat,
    /// 第 1 パス：完全不透明単色（Depth 書き込み有効・ブレンド無効・`OpKill` ゼロ）。
    pub opaque_solid_pso: RenderPipelineId,
    /// 第 2 パス：半透明・角丸 AA・線分・三角形（Depth 読み取り専用・Premultiplied Over）。
    pub translucent_prim_pso: RenderPipelineId,
    /// 第 2 パス：画像 / `StreamSlot` クワッド（Premultiplied Over）。
    pub textured_quad_pso: RenderPipelineId,
    /// 第 2 パス：単一チャネル `R8Unorm` グリフ（Premultiplied Over）。
    pub glyph_r8_pso: RenderPipelineId,
    /// 第 2 パス：サブピクセル `Rgba8Unorm` グリフ（`DUAL_SOURCE_OVER`、対応デバイスのみ）。
    pub glyph_subpixel_pso: Option<RenderPipelineId>,
}

/// 48B `DGPUPC` `PipelineCache`・共通シェーダモジュール・フォーマット適応 PSO 群を管理します。
pub struct GpuPipelineSet {
    pipeline_cache: PipelineCacheId,
    was_warm_loaded: bool,
    record_bgl: BindGroupLayoutId,
    media_bgl: BindGroupLayoutId,
    vs_module: ShaderModuleId,
    fs_opaque_solid: ShaderModuleId,
    fs_translucent_prim: ShaderModuleId,
    fs_textured_quad: ShaderModuleId,
    fs_glyph_r8: ShaderModuleId,
    fs_glyph_subpixel: Option<ShaderModuleId>,
    by_format: Vec<FormatPipelines>,
}

impl GpuPipelineSet {
    /// シェーダ群・48B `PipelineCache`・Set 0 `record_bgl` を生成して `GpuPipelineSet` を構築します。
    ///
    /// `media_bgl` の所有権は呼び出し側（`GpuTextureTable`）が保持し、`destroy` では破棄しません。
    pub fn try_create(
        device: &Device,
        media_bgl: BindGroupLayoutId,
        use_bindless: bool,
        max_bindless_textures: u32,
        initial_cache_bytes: Option<&[u8]>,
    ) -> GuiResult<Self> {
        let (pipeline_cache, was_warm_loaded) = match initial_cache_bytes {
            Some(bytes) if !bytes.is_empty() => {
                let desc = PipelineCacheDescriptor::new()
                    .with_initial_data(bytes)
                    .with_fallback_on_mismatch(true);
                match device.try_create_pipeline_cache(&desc) {
                    Ok((id, status)) => {
                        let warm = matches!(status, PipelineCacheLoadStatus::WarmLoaded { .. });
                        (id, warm)
                    }
                    Err(_) => {
                        let (id, _) =
                            device.try_create_pipeline_cache(&PipelineCacheDescriptor::new())?;
                        (id, false)
                    }
                }
            }
            _ => {
                let (id, _) = device.try_create_pipeline_cache(&PipelineCacheDescriptor::new())?;
                (id, false)
            }
        };

        let record_entries = [BindGroupLayoutEntry {
            binding: 0,
            descriptor_type: DescriptorType::StorageBuffer,
            count: 1,
            visibility: ShaderStage::VERTEX.union(ShaderStage::FRAGMENT),
            flags: BindingFlags::NONE,
        }];
        let record_bgl = match device.try_create_bind_group_layout(&BindGroupLayoutDescriptor {
            entries: &record_entries,
        }) {
            Ok(id) => id,
            Err(e) => {
                let _ = device.try_destroy_pipeline_cache(pipeline_cache);
                return Err(e.into());
            }
        };

        let dual_src = device.capabilities().dual_source_blending;
        let created = create_shader_modules(device, use_bindless, max_bindless_textures, dual_src);
        let (
            vs_module,
            fs_opaque_solid,
            fs_translucent_prim,
            fs_textured_quad,
            fs_glyph_r8,
            fs_glyph_subpixel,
        ) = match created {
            Ok(modules) => modules,
            Err(e) => {
                let _ = device.try_destroy_bind_group_layout(record_bgl);
                let _ = device.try_destroy_pipeline_cache(pipeline_cache);
                return Err(e);
            }
        };

        Ok(Self {
            pipeline_cache,
            was_warm_loaded,
            record_bgl,
            media_bgl,
            vs_module,
            fs_opaque_solid,
            fs_translucent_prim,
            fs_textured_quad,
            fs_glyph_r8,
            fs_glyph_subpixel,
            by_format: Vec::new(),
        })
    }

    /// 初期化時に 48B `DGPUPC` `PipelineCache` がウォームロードされたかを返します。
    pub const fn was_pipeline_cache_warm_loaded(&self) -> bool {
        self.was_warm_loaded
    }

    /// 現在の `PipelineCache` を 48B `DGPUPC` 封筒バイト列へ直列化します。
    pub fn try_export_pipeline_cache_bytes(&self, device: &Device) -> GuiResult<Vec<u8>> {
        Ok(device.try_serialize_pipeline_cache(self.pipeline_cache)?)
    }

    /// Set 0（`StorageBuffer`）の `BindGroupLayoutId` を返します。
    pub const fn record_bind_group_layout(&self) -> BindGroupLayoutId {
        self.record_bgl
    }

    /// 指定カラーフォーマット向けの PSO セットをオンデマンド生成して参照返却します。
    pub fn try_pipelines_for_format(
        &mut self,
        device: &Device,
        format: TextureFormat,
    ) -> GuiResult<&FormatPipelines> {
        if let Some(idx) = self.by_format.iter().position(|p| p.format == format) {
            return self.by_format.get(idx).ok_or_else(|| {
                crate::error::GuiError::from_static(
                    crate::error::GuiErrorKind::InvalidResourceId,
                    "フォーマット PSO インデックス参照に失敗しました。",
                )
            });
        }

        let created = self.create_format_pipelines(device, format)?;
        self.by_format.push(created);
        self.by_format.last().ok_or_else(|| {
            crate::error::GuiError::from_static(
                crate::error::GuiErrorKind::InvalidResourceId,
                "新規作成されたフォーマット PSO の取得に失敗しました。",
            )
        })
    }

    /// 所有する全 PSO・シェーダ・レイアウト・`PipelineCache` を破棄します。
    pub fn destroy(&mut self, device: &Device) {
        for p in self.by_format.drain(..) {
            let _ = device.try_destroy_render_pipeline(p.opaque_solid_pso);
            let _ = device.try_destroy_render_pipeline(p.translucent_prim_pso);
            let _ = device.try_destroy_render_pipeline(p.textured_quad_pso);
            let _ = device.try_destroy_render_pipeline(p.glyph_r8_pso);
            if let Some(sub) = p.glyph_subpixel_pso {
                let _ = device.try_destroy_render_pipeline(sub);
            }
        }
        let _ = device.try_destroy_shader_module(self.vs_module);
        let _ = device.try_destroy_shader_module(self.fs_opaque_solid);
        let _ = device.try_destroy_shader_module(self.fs_translucent_prim);
        let _ = device.try_destroy_shader_module(self.fs_textured_quad);
        let _ = device.try_destroy_shader_module(self.fs_glyph_r8);
        if let Some(sub) = self.fs_glyph_subpixel.take() {
            let _ = device.try_destroy_shader_module(sub);
        }
        let _ = device.try_destroy_bind_group_layout(self.record_bgl);
        let _ = device.try_destroy_pipeline_cache(self.pipeline_cache);
    }

    fn create_format_pipelines(
        &self,
        device: &Device,
        format: TextureFormat,
    ) -> GuiResult<FormatPipelines> {
        let geom_layouts = [self.record_bgl];
        let media_layouts = [self.record_bgl, self.media_bgl];

        let target_replace = [ColorTargetState::replace(format)];
        let target_premul = [ColorTargetState {
            format,
            blend: Some(PREMUL_OVER_BLEND),
            write_mask: ColorWriteMask::ALL,
        }];
        let target_dual = [ColorTargetState {
            format,
            blend: Some(BlendState::DUAL_SOURCE_OVER),
            write_mask: ColorWriteMask::ALL,
        }];

        let ds_write =
            DepthStencilState::depth(TextureFormat::Depth32Float, true, CompareFunction::Less);
        let ds_read =
            DepthStencilState::depth(TextureFormat::Depth32Float, false, CompareFunction::Less);

        let opaque_solid_pso = create_pso(
            device,
            &geom_layouts,
            self.vs_module,
            self.fs_opaque_solid,
            &target_replace,
            ds_write,
            self.pipeline_cache,
        )?;
        let translucent_prim_pso = match create_pso(
            device,
            &geom_layouts,
            self.vs_module,
            self.fs_translucent_prim,
            &target_premul,
            ds_read,
            self.pipeline_cache,
        ) {
            Ok(id) => id,
            Err(e) => {
                let _ = device.try_destroy_render_pipeline(opaque_solid_pso);
                return Err(e);
            }
        };
        let textured_quad_pso = match create_pso(
            device,
            &media_layouts,
            self.vs_module,
            self.fs_textured_quad,
            &target_premul,
            ds_read,
            self.pipeline_cache,
        ) {
            Ok(id) => id,
            Err(e) => {
                let _ = device.try_destroy_render_pipeline(opaque_solid_pso);
                let _ = device.try_destroy_render_pipeline(translucent_prim_pso);
                return Err(e);
            }
        };
        let glyph_r8_pso = match create_pso(
            device,
            &media_layouts,
            self.vs_module,
            self.fs_glyph_r8,
            &target_premul,
            ds_read,
            self.pipeline_cache,
        ) {
            Ok(id) => id,
            Err(e) => {
                let _ = device.try_destroy_render_pipeline(opaque_solid_pso);
                let _ = device.try_destroy_render_pipeline(translucent_prim_pso);
                let _ = device.try_destroy_render_pipeline(textured_quad_pso);
                return Err(e);
            }
        };
        let glyph_subpixel_pso = match self.fs_glyph_subpixel {
            Some(fs_sub) => match create_pso(
                device,
                &media_layouts,
                self.vs_module,
                fs_sub,
                &target_dual,
                ds_read,
                self.pipeline_cache,
            ) {
                Ok(id) => Some(id),
                Err(e) => {
                    let _ = device.try_destroy_render_pipeline(opaque_solid_pso);
                    let _ = device.try_destroy_render_pipeline(translucent_prim_pso);
                    let _ = device.try_destroy_render_pipeline(textured_quad_pso);
                    let _ = device.try_destroy_render_pipeline(glyph_r8_pso);
                    return Err(e);
                }
            },
            None => None,
        };

        Ok(FormatPipelines {
            format,
            opaque_solid_pso,
            translucent_prim_pso,
            textured_quad_pso,
            glyph_r8_pso,
            glyph_subpixel_pso,
        })
    }
}

fn create_shader_modules(
    device: &Device,
    use_bindless: bool,
    max_bindless_textures: u32,
    dual_src: bool,
) -> GuiResult<(
    ShaderModuleId,
    ShaderModuleId,
    ShaderModuleId,
    ShaderModuleId,
    ShaderModuleId,
    Option<ShaderModuleId>,
)> {
    let mut created: Vec<ShaderModuleId> = Vec::with_capacity(6);
    let make = |words: &[u32], list: &mut Vec<ShaderModuleId>| -> GuiResult<ShaderModuleId> {
        match device.try_create_shader_module(words) {
            Ok(id) => {
                list.push(id);
                Ok(id)
            }
            Err(e) => {
                for id in list.drain(..) {
                    let _ = device.try_destroy_shader_module(id);
                }
                Err(e.into())
            }
        }
    };

    let vs_words = build_gui_vertex_spirv()?;
    let vs = make(&vs_words, &mut created)?;
    let fs_op_words = build_opaque_solid_frag_spirv()?;
    let fs_op = make(&fs_op_words, &mut created)?;
    let fs_tr_words = build_translucent_prim_frag_spirv()?;
    let fs_tr = make(&fs_tr_words, &mut created)?;
    let fs_tx_words = build_textured_quad_frag_spirv(use_bindless, max_bindless_textures)?;
    let fs_tx = make(&fs_tx_words, &mut created)?;
    let fs_r8_words = build_glyph_r8_frag_spirv(use_bindless, max_bindless_textures)?;
    let fs_r8 = make(&fs_r8_words, &mut created)?;
    let fs_sub = if dual_src {
        let fs_sub_words = build_glyph_subpixel_frag_spirv(use_bindless, max_bindless_textures)?;
        Some(make(&fs_sub_words, &mut created)?)
    } else {
        None
    };

    Ok((vs, fs_op, fs_tr, fs_tx, fs_r8, fs_sub))
}

fn create_pso(
    device: &Device,
    layouts: &[BindGroupLayoutId],
    vs: ShaderModuleId,
    fs: ShaderModuleId,
    targets: &[ColorTargetState],
    depth_stencil: DepthStencilState,
    cache: PipelineCacheId,
) -> GuiResult<RenderPipelineId> {
    let desc = RenderPipelineDescriptor {
        layouts,
        push_constant_size: GPU_PUSH_CONSTANTS_SIZE,
        vertex: VertexState {
            module: vs,
            entry_point: "main",
            buffers: &[],
        },
        fragment: Some(FragmentState {
            module: fs,
            entry_point: "main",
            targets,
        }),
        primitive: PrimitiveState {
            topology: PrimitiveTopology::TriangleList,
            ..PrimitiveState::default()
        },
        depth_stencil: Some(depth_stencil),
        cache: Some(cache),
    };
    Ok(device.try_create_render_pipeline(&desc)?)
}
