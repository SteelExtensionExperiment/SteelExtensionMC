//! Registered tables against compiled vanilla tables, and registration errors.

use std::{fs, path::Path};

use futures::executor::block_on;
use serde_json::Value;
use text_components::TextComponent;

use steel_registry::{REGISTRY, RegistryExt, init_vanilla_registry, item_stack::ItemStack};
use steel_utils::{
    Identifier,
    random::{Random, legacy_random::LegacyRandom},
};

use super::*;
use crate::loot::{
    LOOT_TABLES, LootContext, LootTable, LootTableBehaviorRegistry, LootTableRegistry, NameTarget,
    OperationResult, vanilla_loot_tables,
};

const CHEST_TABLES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../steel-utils/build_assets/builtin_datapacks/minecraft/loot_table/chests"
);
const VANILLA_CHEST_TABLE_COUNT: usize = 58;
const SEEDS: u64 = 48;

fn key(value: &Value) -> Identifier {
    value
        .as_str()
        .and_then(|key| key.parse().ok())
        .unwrap_or_else(|| panic!("bad key {value}"))
}

fn list(value: Option<&Value>) -> Vec<&Value> {
    match value {
        None => Vec::new(),
        Some(Value::Array(values)) => values.iter().collect(),
        Some(value) => vec![value],
    }
}

fn int(value: &Value) -> IntProvider {
    match value {
        Value::Object(map) => {
            assert_eq!(map["type"], "minecraft:uniform", "{value}");
            IntProvider::Uniform {
                min: map["min"].as_i64().expect("int min") as i32,
                max: map["max"].as_i64().expect("int max") as i32,
            }
        }
        value => IntProvider::Constant(value.as_i64().expect("int") as i32),
    }
}

fn float(value: &Value) -> FloatProvider {
    match value {
        Value::Object(map) => {
            assert_eq!(map["type"], "minecraft:uniform", "{value}");
            FloatProvider::Uniform {
                min: map["min"].as_f64().expect("float min") as f32,
                max: map["max"].as_f64().expect("float max") as f32,
            }
        }
        value => FloatProvider::Constant(value.as_f64().expect("float") as f32),
    }
}

fn set<T: 'static>(
    value: &Value,
    by_key: impl Fn(&Identifier) -> Option<&'static T>,
) -> RegistrySet<T> {
    match value {
        Value::String(text) if text.starts_with('#') => {
            RegistrySet::Tag(text[1..].parse().expect("tag key"))
        }
        Value::String(_) => RegistrySet::Entries(vec![by_key(&key(value)).expect("entry")]),
        Value::Array(values) => RegistrySet::Entries(
            values
                .iter()
                .map(|value| by_key(&key(value)).expect("entry"))
                .collect(),
        ),
        value => panic!("bad holder set {value}"),
    }
}

fn flag(value: &Value, field: &str, default: bool) -> bool {
    value
        .get(field)
        .map_or(default, |flag| flag.as_bool().expect("bool"))
}

fn condition(value: &Value) -> LootConditionSpec {
    match value["type"].as_str().expect("condition type") {
        "minecraft:random_chance" => LootConditionSpec::RandomChance(float(&value["chance"])),
        "minecraft:inverted" => LootConditionSpec::Inverted(Box::new(condition(&value["term"]))),
        "minecraft:location_check" => LootConditionSpec::LocationCheck {
            biomes: value["predicate"]
                .get("biomes")
                .map(|biomes| set(biomes, |key| REGISTRY.biomes.by_key(key))),
            offset: ["offsetX", "offsetY", "offsetZ"].map(|field| {
                value
                    .get(field)
                    .map_or(0, |offset| offset.as_i64().expect("offset") as i32)
            }),
        },
        other => panic!("unexpected condition {other}"),
    }
}

fn conditions(value: Option<&Value>) -> Vec<LootConditionSpec> {
    list(value).into_iter().map(condition).collect()
}

fn function(value: &Value) -> LootFunctionSpec {
    let enchantments = |value: &Value| set(value, |key| REGISTRY.enchantments.by_key(key));
    match value["type"].as_str().expect("modifier type") {
        "minecraft:set_count" => LootFunctionSpec::SetCount {
            count: int(&value["count"]),
            add: flag(value, "add", false),
        },
        "minecraft:set_damage" => LootFunctionSpec::SetDamage {
            damage: float(&value["damage"]),
            add: flag(value, "add", false),
        },
        "minecraft:enchant_randomly" => LootFunctionSpec::EnchantRandomly {
            options: value.get("options").map(enchantments),
            only_compatible: flag(value, "only_compatible", true),
            include_additional_cost_component: flag(
                value,
                "include_additional_cost_component",
                false,
            ),
        },
        "minecraft:enchant_with_levels" => LootFunctionSpec::EnchantWithLevels {
            levels: int(&value["levels"]),
            options: value.get("options").map(enchantments),
            include_additional_cost_component: flag(
                value,
                "include_additional_cost_component",
                false,
            ),
        },
        "minecraft:set_enchantments" => LootFunctionSpec::SetEnchantments {
            enchantments: value["enchantments"]
                .as_object()
                .expect("enchantments")
                .iter()
                .map(|(enchantment, level)| {
                    let enchantment = key(&Value::String(enchantment.clone()));
                    (
                        REGISTRY
                            .enchantments
                            .by_key(&enchantment)
                            .expect("enchantment"),
                        int(level),
                    )
                })
                .collect(),
            add: flag(value, "add", false),
        },
        "minecraft:set_potion" => LootFunctionSpec::SetPotion(
            REGISTRY.potions.by_key(&key(&value["id"])).expect("potion"),
        ),
        "minecraft:set_stew_effect" => LootFunctionSpec::SetStewEffect,
        "minecraft:set_instrument" => {
            LootFunctionSpec::SetInstrument(set(&value["options"], |key| {
                REGISTRY.instruments.by_key(key)
            }))
        }
        "minecraft:set_name" => LootFunctionSpec::SetName {
            name: value.get("name").map(|name| {
                serde_json::from_value::<TextComponent>(name.clone()).expect("text component")
            }),
            target: match value.get("target").and_then(Value::as_str) {
                None | Some("custom_name") => NameTarget::CustomName,
                Some("item_name") => NameTarget::ItemName,
                Some(other) => panic!("unexpected name target {other}"),
            },
        },
        "minecraft:set_ominous_bottle_amplifier" => {
            LootFunctionSpec::SetOminousBottleAmplifier(int(&value["amplifier"]))
        }
        "minecraft:exploration_map" => LootFunctionSpec::ExplorationMap {
            destination: set(&value["destination"], |key| REGISTRY.structures.by_key(key)),
            decoration: REGISTRY
                .map_decoration_types
                .by_key(
                    &value
                        .get("decoration")
                        .map_or(Identifier::vanilla_static("mansion"), key),
                )
                .expect("decoration"),
            zoom: value
                .get("zoom")
                .map_or(2, |zoom| zoom.as_i64().expect("zoom") as i8),
            search_radius: value
                .get("search_radius")
                .map_or(50, |radius| radius.as_i64().expect("radius") as i32),
            skip_existing_chunks: flag(value, "skip_existing_chunks", true),
        },
        "minecraft:filtered" => {
            assert_eq!(
                value["item_filter"]["predicates"]["minecraft:map_id"],
                serde_json::json!({})
            );
            LootFunctionSpec::Filtered {
                item_filter: ItemFilter::HasMapId,
                on_pass: modifiers(value.get("on_pass")),
                on_fail: modifiers(value.get("on_fail")),
            }
        }
        "minecraft:discard" => LootFunctionSpec::Discard,
        other => panic!("unexpected modifier {other}"),
    }
}

fn modifiers(value: Option<&Value>) -> Vec<LootModifierSpec> {
    list(value)
        .into_iter()
        .map(|value| LootModifierSpec {
            function: function(value),
            conditions: conditions(value.get("condition")),
        })
        .collect()
}

fn entry(value: &Value) -> LootEntrySpec {
    let kind = match value["type"].as_str().expect("entry type") {
        "minecraft:item" => {
            let item = REGISTRY.items.by_key(&key(&value["name"])).expect("item");
            LootEntryKind::Item(ItemStack::new(item))
        }
        "minecraft:empty" => LootEntryKind::Empty,
        "minecraft:loot_table" => LootEntryKind::Table(key(&value["value"])),
        other => panic!("unexpected entry {other}"),
    };
    LootEntrySpec {
        kind,
        weight: value
            .get("weight")
            .map_or(1, |weight| weight.as_i64().expect("weight") as i32),
        quality: value
            .get("quality")
            .map_or(0, |quality| quality.as_i64().expect("quality") as i32),
        conditions: conditions(value.get("condition")),
        modifiers: modifiers(value.get("modifier")),
    }
}

fn pool(value: &Value) -> LootPoolSpec {
    LootPoolSpec {
        rolls: int(&value["rolls"]),
        bonus_rolls: value
            .get("bonus_rolls")
            .map_or(FloatProvider::Constant(0.0), float),
        entries: value["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .map(entry)
            .collect(),
        conditions: conditions(value.get("condition")),
        modifiers: modifiers(value.get("modifier")),
    }
}

fn chest_tables() -> Vec<(Identifier, RegisteredPools)> {
    fn collect(dir: &Path, root: &Path, out: &mut Vec<(Identifier, RegisteredPools)>) {
        for entry in fs::read_dir(dir).expect("chest table directory") {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                collect(&path, root, out);
                continue;
            }
            let relative = path
                .strip_prefix(root)
                .expect("relative path")
                .with_extension("");
            let key = Identifier::vanilla(format!("chests/{}", relative.to_string_lossy()));
            let table: Value =
                serde_json::from_str(&fs::read_to_string(&path).expect("table file"))
                    .expect("json");
            out.push((
                key,
                RegisteredPools {
                    pools: table["pools"]
                        .as_array()
                        .expect("pools")
                        .iter()
                        .map(pool)
                        .collect(),
                    modifiers: modifiers(table.get("modifier")),
                },
            ));
        }
    }
    let mut tables = Vec::new();
    collect(
        Path::new(CHEST_TABLES),
        Path::new(CHEST_TABLES),
        &mut tables,
    );
    tables.sort_by(|(left, _), (right, _)| left.cmp(right));
    tables
}

fn run(table: &LootTable, tables: &LootTableBehaviorRegistry, seed: u64) -> (String, i64) {
    let mut random = LegacyRandom::from_seed(seed);
    let mut context = LootContext::new(&mut random);
    context.tables = Some(tables);
    let items: OperationResult<Vec<ItemStack>> =
        block_on(table.get_random_items_async(&mut context));
    (format!("{items:?}"), random.next_i64())
}

/// SC-002: every vanilla chest table rebuilt as registered pools gives the same
/// items and leaves the random in the same state as its compiled version.
#[test]
fn registered_chest_tables_match_compiled_tables() {
    init_vanilla_registry();
    let specs = chest_tables();
    assert_eq!(specs.len(), VANILLA_CHEST_TABLE_COUNT);
    let compiled = LootTableBehaviorRegistry::new();
    let mut registered = LootTableBehaviorRegistry::new();
    let mut identities = Vec::new();
    for (key, pools) in specs {
        let table = LOOT_TABLES.by_key(&key).expect("vanilla chest table");
        registered.register_spec(table, pools);
        identities.push(table);
    }
    registered.resolve_resumption();
    for table in identities {
        for seed in 0..SEEDS {
            assert_eq!(
                run(table, &registered, seed),
                run(table, &compiled, seed),
                "{} seed {seed}",
                table.key
            );
        }
    }
}

fn batch(namespace: &str, tables: Vec<LootTableSpec>) -> LootRegistrationBatch {
    LootRegistrationBatch {
        namespace: namespace.to_owned(),
        tables,
        appended: Vec::new(),
    }
}

fn table(key: &str, pools: Vec<LootPoolSpec>) -> LootTableSpec {
    LootTableSpec {
        key: key.parse().expect("key"),
        param_set: Identifier::vanilla_static("chest"),
        random_sequence: None,
        pools,
        modifiers: Vec::new(),
    }
}

fn single_pool(entry: LootEntrySpec) -> Vec<LootPoolSpec> {
    vec![LootPoolSpec {
        rolls: IntProvider::Constant(1),
        bonus_rolls: FloatProvider::Constant(0.0),
        entries: vec![entry],
        conditions: Vec::new(),
        modifiers: Vec::new(),
    }]
}

fn table_entry(key: &str) -> LootEntrySpec {
    LootEntrySpec {
        kind: LootEntryKind::Table(key.parse().expect("key")),
        weight: 1,
        quality: 0,
        conditions: Vec::new(),
        modifiers: Vec::new(),
    }
}

fn vanilla_registry() -> LootTableRegistry {
    let mut tables = LootTableRegistry::new();
    vanilla_loot_tables::register_loot_tables(&mut tables);
    tables
}

fn error(results: &[Result<(), String>], index: usize) -> &str {
    results[index]
        .as_ref()
        .expect_err("registration should fail")
}

/// D8: each invalid registration fails with its table and path; later
/// registrations may be named before they appear.
#[test]
fn registration_errors_name_table_and_path() {
    init_vanilla_registry();
    let tables = vanilla_registry();
    let mut bad_values = single_pool(table_entry("demo:later"));
    bad_values[0].entries[0].weight = -1;
    bad_values[0].rolls = IntProvider::Uniform { min: 3, max: 1 };
    bad_values[0].modifiers.push(LootModifierSpec {
        function: LootFunctionSpec::SetCount {
            count: IntProvider::Constant(MAX_SET_COUNT + 1),
            add: false,
        },
        conditions: Vec::new(),
    });
    let batches = vec![
        batch("demo", vec![table("demo:values", bad_values)]),
        batch(
            "demo",
            vec![
                table("other:foreign", Vec::new()),
                table("minecraft:chests/x", Vec::new()),
            ],
        ),
        batch(
            "demo",
            vec![table(
                "demo:missing",
                single_pool(table_entry("demo:nowhere")),
            )],
        ),
        batch(
            "demo",
            vec![table(
                "demo:cycle_a",
                single_pool(table_entry("demo:cycle_b")),
            )],
        ),
        batch(
            "demo",
            vec![table(
                "demo:cycle_b",
                single_pool(table_entry("demo:cycle_a")),
            )],
        ),
        batch(
            "demo",
            vec![
                table("demo:later", Vec::new()),
                table("demo:later", Vec::new()),
            ],
        ),
        LootRegistrationBatch {
            namespace: "demo".to_owned(),
            tables: Vec::new(),
            appended: vec![(
                Identifier::vanilla_static("chests/nothing_here"),
                Vec::new(),
            )],
        },
    ];
    let results = validate_batches(&batches, &tables);

    let values = error(&results, 0);
    assert!(
        values.contains("tables[0] demo:values.pools[0].rolls: min 3 is above max 1"),
        "{values}"
    );
    assert!(
        values.contains("demo:values.pools[0].entries[0]: weight -1 is negative"),
        "{values}"
    );
    assert!(
        values.contains("demo:values.pools[0].modifiers[0]: set_count above 64"),
        "{values}"
    );
    assert!(
        !values.contains("unknown loot table"),
        "a later registration's key is known: {values}"
    );

    let names = error(&results, 1);
    assert!(
        names.contains("other:foreign: key must use namespace demo"),
        "{names}"
    );
    assert!(
        names.contains("minecraft:chests/x: the minecraft namespace is reserved"),
        "{names}"
    );
    assert!(
        error(&results, 2)
            .contains("demo:missing.pools[0].entries[0]: unknown loot table demo:nowhere")
    );
    let cycle = error(&results, 3);
    assert!(
        cycle.contains("reference cycle") && cycle.contains("demo:cycle_a"),
        "{cycle}"
    );
    assert!(error(&results, 5).contains("tables[1] demo:later: key is already registered"));
    assert!(error(&results, 6).contains("chests/nothing_here: no table has this key"));
}

/// D7: a pool appended to a vanilla table that a registered table references
/// may not form a cycle back through that table.
#[test]
fn appended_pools_join_cycle_detection() {
    init_vanilla_registry();
    let tables = vanilla_registry();
    let batches = vec![LootRegistrationBatch {
        namespace: "demo".to_owned(),
        tables: vec![table(
            "demo:wrapper",
            single_pool(table_entry("minecraft:chests/simple_dungeon")),
        )],
        appended: vec![(
            Identifier::vanilla_static("chests/simple_dungeon"),
            single_pool(table_entry("demo:wrapper")),
        )],
    }];
    let results = validate_batches(&batches, &tables);
    assert!(
        error(&results, 0).contains("reference cycle"),
        "{results:?}"
    );
}
