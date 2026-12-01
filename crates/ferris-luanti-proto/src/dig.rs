//! How long a node takes to dig and how far a tool reaches.
//!
//! These are the rules the server applies to a dig, so a client that follows
//! them sends a `DIGGING_COMPLETED` the server accepts: `getDigParams` and
//! `calculateResultWear` in `tool.cpp`, and `getToolRange` and
//! `Server::checkInteractDistance` (verified against Luanti 5.18.0). The
//! functions are pure; looking up the node's groups and the wielded tool is
//! the caller's job.

use std::collections::BTreeMap;

use crate::content::ToolCapabilities;

/// How the server limits where an interaction may reach: the target may be
/// this much further than the tool's range, in nodes. It allows for the
/// largest node boxes: "cube diagonal * 1.5 ... sqrt(3) * 1.5 ≅ 2.6"
/// (`Server::checkInteractDistance`).
pub const REACH_SLACK: f32 = 2.6;

/// How far a hand or tool reaches in nodes when neither says
/// (`getToolRange`).
pub const DEFAULT_RANGE: f32 = 4.0;

/// How high above the player's feet its eyes are, which is where the server
/// measures reach from: `PlayerSAO::getEyeOffset`, with the default
/// `eye_height` of 1.625 from the `PlayerSAO` constructor. A game can change
/// it with object properties, which the client crate reads
/// (`Session::eye_height`).
pub const DEFAULT_EYE_HEIGHT: f32 = 1.625;

/// The result of digging a node with a tool.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DigParams {
    /// Whether the tool can dig it at all.
    pub diggable: bool,
    /// How long it takes, in seconds.
    pub time: f32,
    /// How much the tool wears, out of 65536.
    pub wear: u32,
    /// The node group that decided it (empty if not diggable).
    pub main_group: String,
}

/// What digging a node with `tool` takes: `getDigParams`. `groups` are the
/// node's groups, `initial_wear` the tool's wear so far.
pub fn dig_params(
    groups: &BTreeMap<String, i16>,
    tool: &ToolCapabilities,
    initial_wear: u16,
) -> DigParams {
    let group = |name: &str| i32::from(groups.get(name).copied().unwrap_or(0));
    // "dig_immediate" defaults to a fixed time and no wear, unless the tool
    // has a say about that group
    if !tool.group_caps.contains_key("dig_immediate") {
        match group("dig_immediate") {
            2 => {
                return DigParams {
                    diggable: true,
                    time: 0.5,
                    wear: 0,
                    main_group: "dig_immediate".into(),
                };
            }
            3 => {
                return DigParams {
                    diggable: true,
                    time: 0.0,
                    wear: 0,
                    main_group: "dig_immediate".into(),
                };
            }
            _ => {}
        }
    }
    let mut best = DigParams {
        diggable: false,
        time: 0.0,
        wear: 0,
        main_group: String::new(),
    };
    let level = group("level");
    for (name, cap) in &tool.group_caps {
        let level_diff = i32::from(cap.max_level) - level;
        if level_diff < 0 {
            continue;
        }
        let rating = group(name);
        // `getTime`: the first entry for exactly this rating
        let Some(&(_, mut time)) = cap.times.iter().find(|(r, _)| i32::from(*r) == rating) else {
            continue;
        };
        if level_diff > 1 {
            time /= level_diff as f32;
        }
        if !best.diggable || time < best.time {
            // uses grow threefold with each level of difference
            let uses = (f64::from(cap.uses.max(0)) * 3f64.powi(level_diff)).min(65535.0);
            best = DigParams {
                diggable: true,
                time,
                wear: result_wear(uses as u32, initial_wear),
                main_group: name.clone(),
            };
        }
    }
    best
}

/// How much one use wears a tool that lasts `uses` uses, given its wear so
/// far (`calculateResultWear`). 0 uses means it never wears.
pub fn result_wear(uses: u32, initial_wear: u16) -> u32 {
    if uses == 0 {
        return 0;
    }
    let wear_normal = 65536 / uses;
    // the number of uses that have to carry one extra point (a u16 there)
    let blocks_oversize = (65536 % uses) as u16;
    let mut wear_extra = 0;
    if blocks_oversize > 0 {
        let blocks_normal = (uses as u16).wrapping_sub(blocks_oversize);
        let wear_extra_at = (u32::from(blocks_normal).wrapping_mul(wear_normal)) as u16;
        if initial_wear >= wear_extra_at {
            wear_extra = 1;
        }
    }
    wear_normal + wear_extra
}

/// How far the wielded item reaches, in nodes (`getToolRange`). Each range
/// is the item's `range` property, or its `"range"` metadata where there is
/// one; a negative range means "not set".
pub fn tool_range(wielded_range: f32, hand_range: f32) -> f32 {
    if wielded_range < 0.0 && hand_range >= 0.0 {
        hand_range
    } else if wielded_range < 0.0 {
        DEFAULT_RANGE
    } else {
        wielded_range
    }
}

/// Whether the server accepts a target `distance` nodes from the player's
/// eyes for a tool that reaches `range` nodes. This is only the server's
/// anti-cheat test (`anticheat_flags`' interaction check, on by default,
/// off for a singleplayer game), not what Luanti's own client lets you
/// point at.
pub fn within_reach(distance: f32, range: f32) -> bool {
    distance <= range + REACH_SLACK
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::ToolGroupCap;

    fn groups(list: &[(&str, i16)]) -> BTreeMap<String, i16> {
        list.iter().map(|&(n, v)| (n.to_string(), v)).collect()
    }

    /// `(group, uses, max level, [(rating, seconds)])`
    type Cap<'a> = (&'a str, i16, i16, &'a [(i16, f32)]);

    fn tool(caps: &[Cap]) -> ToolCapabilities {
        ToolCapabilities {
            group_caps: caps
                .iter()
                .map(|&(name, uses, max_level, times)| {
                    (
                        name.to_string(),
                        ToolGroupCap {
                            uses,
                            max_level,
                            times: times.to_vec(),
                        },
                    )
                })
                .collect(),
            ..ToolCapabilities::default()
        }
    }

    #[test]
    fn dig_immediate_is_a_fixed_time_with_no_wear() {
        let hand = tool(&[]);
        let p = dig_params(&groups(&[("dig_immediate", 2)]), &hand, 0);
        assert_eq!((p.diggable, p.time, p.wear), (true, 0.5, 0));
        let p = dig_params(&groups(&[("dig_immediate", 3)]), &hand, 0);
        assert_eq!((p.diggable, p.time), (true, 0.0));
        // a tool with its own dig_immediate cap decides for itself
        let t = tool(&[("dig_immediate", 0, 0, &[])]);
        assert!(!dig_params(&groups(&[("dig_immediate", 2)]), &t, 0).diggable);
    }

    #[test]
    fn the_fastest_matching_group_wins_and_levels_speed_it_up() {
        // a pick: cracky rating 1 takes 4 s, rating 2 takes 8 s; max level 2
        let pick = tool(&[("cracky", 20, 2, &[(1, 4.0), (2, 8.0)])]);
        let p = dig_params(&groups(&[("cracky", 1)]), &pick, 0);
        // level 0 node: level difference 2, so the time is halved
        assert_eq!(
            (p.diggable, p.time, p.main_group.as_str()),
            (true, 2.0, "cracky")
        );
        // uses 20 * 3^2 = 180: 65536 / 180 = 364 with a remainder
        assert_eq!(p.wear, result_wear(180, 0));
        // a node of level 2: difference 0, full time, 20 uses
        let p = dig_params(&groups(&[("cracky", 2), ("level", 2)]), &pick, 0);
        assert_eq!((p.time, p.wear), (8.0, result_wear(20, 0)));
        // a node of a level above the tool's cannot be dug
        assert!(!dig_params(&groups(&[("cracky", 1), ("level", 3)]), &pick, 0).diggable);
        // nor one whose rating the tool has no time for
        assert!(!dig_params(&groups(&[("cracky", 3)]), &pick, 0).diggable);
        // nor one outside the tool's groups
        assert!(!dig_params(&groups(&[("crumbly", 1)]), &pick, 0).diggable);
    }

    #[test]
    fn of_two_groups_the_quicker_is_chosen() {
        let t = tool(&[
            ("choppy", 10, 1, &[(2, 3.0)]),
            ("snappy", 10, 1, &[(2, 1.5)]),
        ]);
        let p = dig_params(&groups(&[("choppy", 2), ("snappy", 2)]), &t, 0);
        assert_eq!((p.time, p.main_group.as_str()), (1.5, "snappy"));
    }

    #[test]
    fn wear_divides_65536_over_the_uses() {
        assert_eq!(result_wear(0, 0), 0);
        assert_eq!(result_wear(128, 0), 512);
        // Luanti's own example: 130 uses is 504 each, and the last ones 505
        assert_eq!(result_wear(130, 0), 504);
        assert_eq!(result_wear(130, 65000), 505);
        assert_eq!(result_wear(1, 0), 65536);
    }

    #[test]
    fn range_prefers_the_wielded_item_then_the_hand_then_four() {
        assert_eq!(tool_range(5.0, 3.0), 5.0);
        assert_eq!(tool_range(-1.0, 3.0), 3.0);
        assert_eq!(tool_range(-1.0, -1.0), 4.0);
        assert_eq!(tool_range(0.0, 9.0), 0.0);
    }

    #[test]
    fn reach_allows_the_slack_and_no_more() {
        assert!(within_reach(6.6, 4.0));
        assert!(!within_reach(6.7, 4.0));
    }
}
