#[stabby::host_api]
/// Content registration capabilities borrowed during startup.
pub mod api {
    #[cfg(feature = "host")]
    use crate::host::content::{self, ContentRegistration};
    use crate::{
        ApiResult, BlockPos, BlockState, Registry, World,
        block_behavior::{DynBlockBehavior, OriginalBlockBehavior},
        content::{
            BedDefinition, BiomeDefinition, BlockDefinition, BlockItemDefinition, EntityDefinition,
            FluidDefinition, ItemDefinition, ItemDisplay, MultiblockDisplay, RegisteredFluid,
            SlabMaterial, TextureFallback,
        },
    };
    use stabby::{
        option::Option as ApiOption, slice::Slice, str::Str, string::String as ApiString,
        vec::Vec as ApiVec,
    };

    /// Exclusive access before the content registries freeze.
    #[opaque]
    pub struct ContentRegistry<'a>(&'a mut ContentRegistration<'a>);

    impl<'a> ContentRegistry<'a> {
        /// Registers a namespaced boolean game rule for player food exhaustion.
        /// It defaults to true. Only one extension can register this rule.
        pub fn register_food_exhaustion_rule(&mut self, key: Str<'_>) -> ApiResult<()> {
            content::register_food_exhaustion_rule(self.host_mut().registry, key.as_str())
                .map_err(ApiString::from)
                .into()
        }

        /// Discovers every registered vanilla slab and its placing item.
        #[must_use]
        pub fn slab_materials(&self) -> ApiVec<SlabMaterial> {
            content::slab_materials(self.host().registry)
        }

        /// Registers a complete bed state family and its placing item.
        pub fn register_bed(&mut self, definition: BedDefinition) -> ApiResult<BlockState> {
            content::register_bed(self.host_mut().registry, definition)
                .map_err(ApiString::from)
                .into()
        }

        /// This extension's TOML configuration.
        #[must_use]
        pub fn config(&self) -> ApiString {
            self.host().extension.config.as_str().into()
        }

        /// Absolute path of the extension's private data directory, the one init receives.
        /// It may not exist yet; the host creates it before init.
        #[must_use]
        pub fn data_directory(&self) -> ApiString {
            self.host().extension.data_directory.as_str().into()
        }

        /// Reserves a local menu ID and returns its extension-owned asset prefix.
        /// Call before registering the menu's generated assets.
        pub fn claim_menu_assets(&mut self, id: Str<'_>) -> ApiResult<ApiString> {
            self.host()
                .extension
                .claim_menu_assets(id.as_str())
                .map(ApiString::from)
                .map_err(ApiString::from)
                .into()
        }

        /// Adds a namespaced asset under `assets/` to the combined server pack.
        pub fn add_resource_asset(&mut self, path: Str<'_>, bytes: Slice<'_, u8>) -> ApiResult<()> {
            content::resource_pack::add_asset(
                self.host_mut().registry,
                path.as_str(),
                bytes.as_slice(),
            )
            .map_err(ApiString::from)
            .into()
        }

        /// Adds a PNG and creates a flat item model with the supplied namespaced key.
        /// Menu model keys under `ui/` store their PNGs under `textures/ui/`.
        pub fn register_item_texture(
            &mut self,
            model: Str<'_>,
            png: Slice<'_, u8>,
        ) -> ApiResult<()> {
            content::resource_pack::register_texture(
                self.host_mut().registry,
                model.as_str(),
                png.as_slice(),
                false,
            )
            .map_err(ApiString::from)
            .into()
        }

        /// Adds a PNG and creates a cube model for a placed block or its item.
        pub fn register_block_texture(
            &mut self,
            model: Str<'_>,
            png: Slice<'_, u8>,
        ) -> ApiResult<()> {
            content::resource_pack::register_texture(
                self.host_mut().registry,
                model.as_str(),
                png.as_slice(),
                true,
            )
            .map_err(ApiString::from)
            .into()
        }

        /// Registers a block, its placing item, and a shared cube model from one PNG.
        /// Uses the block's key for the model and applies the fallback per client.
        pub fn register_textured_cube(
            &mut self,
            definition: BlockItemDefinition,
            png: Slice<'_, u8>,
            fallback: TextureFallback,
        ) -> ApiResult<BlockState> {
            self.host_mut()
                .register_block(None, |registry| {
                    content::resource_pack::register_textured_cube(
                        registry,
                        definition,
                        png.as_slice(),
                        fallback,
                    )
                })
                .map_err(ApiString::from)
                .into()
        }

        /// Registers a textured cube with its placing item and custom behavior.
        /// The factory runs after content freezes and receives the registry, the
        /// block's default state, and its default behavior for delegation.
        pub fn register_textured_cube_with_behavior(
            &mut self,
            definition: BlockItemDefinition,
            png: Slice<'_, u8>,
            fallback: TextureFallback,
            factory: extern "C" fn(
                Registry<'_>,
                BlockState,
                OriginalBlockBehavior,
            ) -> ApiResult<DynBlockBehavior>,
        ) -> ApiResult<BlockState> {
            self.host_mut()
                .register_block(Some(factory), |registry| {
                    content::resource_pack::register_textured_cube(
                        registry,
                        definition,
                        png.as_slice(),
                        fallback,
                    )
                })
                .map_err(ApiString::from)
                .into()
        }

        /// Uses a Minecraft head as the no-pack fallback for a contributed item model.
        /// Pass a built-in cubical head key or a Minecraft texture URL or hash.
        /// Use only with centered cube geometry when the model is used in block displays.
        pub fn register_head_fallback(&mut self, model: Str<'_>, skin: Str<'_>) -> ApiResult<()> {
            content::resource_pack::register_head_fallback(
                self.host_mut().registry,
                model.as_str(),
                skin.as_str(),
            )
            .map_err(ApiString::from)
            .into()
        }

        /// Registers a non-placing item with default item behavior.
        pub fn register_item(&mut self, definition: ItemDefinition) -> ApiResult<()> {
            content::register_item(self.host_mut().registry, definition)
                .map_err(ApiString::from)
                .into()
        }

        /// Registers a block without a placing item or default loot table.
        pub fn register_block(&mut self, definition: BlockDefinition) -> ApiResult<BlockState> {
            self.host_mut()
                .register_block(None, |registry| {
                    content::register_block(registry, definition)
                })
                .map_err(ApiString::from)
                .into()
        }

        /// Registers a block and its custom behavior without a placing item.
        /// The factory runs after content freezes, before behavior replacement hooks.
        pub fn register_block_with_behavior(
            &mut self,
            definition: BlockDefinition,
            factory: extern "C" fn(
                Registry<'_>,
                BlockState,
                OriginalBlockBehavior,
            ) -> ApiResult<DynBlockBehavior>,
        ) -> ApiResult<BlockState> {
            self.host_mut()
                .register_block(Some(factory), |registry| {
                    content::register_block(registry, definition)
                })
                .map_err(ApiString::from)
                .into()
        }

        /// Registers a mob type that clients see as its vanilla carrier.
        pub fn register_entity(&mut self, definition: EntityDefinition) -> ApiResult<()> {
            content::register_entity(self.host_mut().registry, definition)
                .map_err(ApiString::from)
                .into()
        }

        /// Registers a biome that clients receive and chunks save by key.
        pub fn register_biome(&mut self, definition: BiomeDefinition) -> ApiResult<()> {
            content::register_biome(self.host_mut().registry, definition)
                .map_err(ApiString::from)
                .into()
        }

        /// Registers a fluid pair, its 16-state liquid block, and its optional bucket.
        pub fn register_fluid(
            &mut self,
            definition: FluidDefinition,
        ) -> ApiResult<RegisteredFluid> {
            content::register_fluid(self.host_mut().registry, definition)
                .map_err(ApiString::from)
                .into()
        }

        /// Registers a block, its placing item, and optionally its self-drop.
        pub fn register_block_item(
            &mut self,
            definition: BlockItemDefinition,
        ) -> ApiResult<BlockState> {
            self.host_mut()
                .register_block(None, |registry| {
                    content::register_block_item(registry, definition)
                })
                .map_err(ApiString::from)
                .into()
        }

        /// Registers a block, its placing item, optional self-drop, and custom behavior.
        /// The factory receives the block's default state and behavior, including placement
        /// and self-drop, and runs before behavior replacement hooks.
        pub fn register_block_item_with_behavior(
            &mut self,
            definition: BlockItemDefinition,
            factory: extern "C" fn(
                Registry<'_>,
                BlockState,
                OriginalBlockBehavior,
            ) -> ApiResult<DynBlockBehavior>,
        ) -> ApiResult<BlockState> {
            self.host_mut()
                .register_block(Some(factory), |registry| {
                    content::register_block_item(registry, definition)
                })
                .map_err(ApiString::from)
                .into()
        }

        /// Registers a placing item, custom behavior and a native persistent inventory type.
        /// The behavior creates the backing entity with `BlockEntityCreation::storage`.
        pub fn register_storage_block(
            &mut self,
            definition: BlockItemDefinition,
            max_slots: u32,
            factory: extern "C" fn(
                Registry<'_>,
                BlockState,
                OriginalBlockBehavior,
            ) -> ApiResult<DynBlockBehavior>,
        ) -> ApiResult<BlockState> {
            self.host_mut()
                .register_block(Some(factory), |registry| {
                    content::register_storage_block(registry, definition, max_slots)
                })
                .map_err(ApiString::from)
                .into()
        }

        /// Registers a display for a previously registered storage block.
        /// When present, it replaces the block's ordinary displays for all clients.
        /// The radius covers the neighboring blocks read by the resolver.
        pub fn register_storage_display(
            &mut self,
            block: Str<'_>,
            radius: u8,
            resolve: extern "C" fn(World<'_>, BlockPos) -> ApiOption<ItemDisplay>,
        ) -> ApiResult<()> {
            crate::host::storage::display::register(
                self.host_mut().registry,
                block.as_str(),
                radius,
                resolve,
            )
            .map_err(ApiString::from)
            .into()
        }

        /// Substitutes one model for the assembled structure. The registered parts' ordinary
        /// displays are sent to packed clients while those parts are outside an assembly.
        pub fn register_multiblock_storage_display(
            &mut self,
            block: Str<'_>,
            radius: u8,
            parts: Slice<'_, BlockState>,
            resolve: extern "C" fn(World<'_>, BlockPos) -> ApiOption<MultiblockDisplay>,
        ) -> ApiResult<()> {
            crate::host::storage::display::register_multiblock(
                self.host_mut().registry,
                block.as_str(),
                radius,
                parts.as_slice(),
                resolve,
            )
            .map_err(ApiString::from)
            .into()
        }
    }

    impl<'a> crate::Hooks<'a> {
        /// Subscribes during pre-init. Content is registered before behaviors,
        /// commands, extension init, and world loading.
        pub fn register_content_registration(
            &mut self,
            callback: extern "C" fn(ContentRegistry<'_>) -> ApiResult<()>,
        ) -> ApiResult<()> {
            content::subscribe(self.host_mut(), move |registry| callback(registry))
                .map_err(ApiString::from)
                .into()
        }

        #[doc(hidden)]
        pub fn register_content_callback(
            &mut self,
            callback: extern "C" fn(ContentRegistry<'_>, u64) -> ApiResult<()>,
            token: u64,
        ) -> ApiResult<()> {
            content::subscribe(self.host_mut(), move |registry| callback(registry, token))
                .map_err(ApiString::from)
                .into()
        }
    }
}
