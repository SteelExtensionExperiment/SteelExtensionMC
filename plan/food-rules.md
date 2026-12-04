# Extension: food-rules

> Source: `SteelExtensionExperiment/extension-example@pvp-event`, crate `food-rules/`.
> Written for the previous native extension API (`steel-extension-api`, stabby dylibs). Recorded here as input for the Steel Graph design ([plan.md](plan.md)).

## Purpose
Adds a per-world game rule that turns player food exhaustion on or off.

## Dependencies
None.

## Behavior
- Game rule `food_rules:food_exhaustion`, default `true`, set per world:
  ```mcfunction
  /gamerule food_rules:food_exhaustion false
  /gamerule food_rules:food_exhaustion true
  ```
- **`false`:** accumulated exhaustion is paused, and no new exhaustion comes from activity, damage, hunger effects or natural regeneration. Players can still eat, regenerate health, and take starvation damage if their hunger bar is already empty.
- **`true`:** normal exhaustion resumes.
- **Reuse:** other extensions can register the same behavior under their own namespaced key with `ContentRegistry::register_food_exhaustion_rule` in `Hooks::on_content`. Only one extension can register this rule per server.

## Implementation (complete source, about 20 lines)
```rust
const FOOD_EXHAUSTION_RULE: &str = "food_rules:food_exhaustion";

fn pre_init(mut hooks: Hooks<'_>) -> Result<(), String> {
    hooks.on_content(|registry| {
        registry.register_food_exhaustion_rule(FOOD_EXHAUSTION_RULE.into()).into_result()
    })
}
fn init(_context: ExtensionContext<'_>) -> Result<(), String> { Ok(()) }
steel_extension_api::export_extension!("food-rules", pre_init, init);
```

## Host capabilities used (old API)
- `on_content`: the content registration phase, before registries freeze.
- `register_food_exhaustion_rule(key)`: a host-provided, purpose-built hook. The host owns the gameplay logic (exhaustion accounting); the extension only chooses the rule key.

## Notes for the API design round (not decisions)
- The extension contains no gameplay code. All of it is a **host feature exposed as a registration call**, and the rule is checked inside the player tick. Anything that changes vanilla mechanics this deeply needs a server-side hook point.
- Registering a game rule must happen before the registries freeze. This belongs to the in-process / content track, or to a declarative startup manifest that a node sends before the freeze.
- Once registered, the rule could also be exposed as a parameter of the `steel` node (Phase 6 idea in [plan.md](plan.md)), but the effect itself stays server code.
