//! Inventories: item stacks, lists, and the actions that change them.
//!
//! The server sends an inventory as text (`Inventory::serialize` and
//! `InventoryList::serialize` in `inventory.cpp`, verified against Luanti
//! 5.18.0), and a client sends actions as text too
//! (`inventorymanager.cpp` / `inventorymanager.h`). Both are lines of
//! space-separated fields, so most of this module is careful string
//! handling. Stack names and metadata are bytes in Luanti; names here are
//! lossy UTF-8 and metadata values stay bytes.
//!
//! Not supported: the item string formats Luanti dropped in 2011 and 2012
//! (`MaterialItem`, `node`, `craft`, `tool` and friends), which a current
//! server never sends. They are an error here.

use std::collections::BTreeMap;

use crate::wire::{V3s16, WireError};

/// The longest list this accepts. Luanti allocates whatever size the server
/// names; Ferris Luanti refuses lists past this so a bogus size cannot allocate
/// gigabytes. (Ferris Luanti's own limit; real lists have tens of slots.)
pub const MAX_LIST_SIZE: u32 = 65_536;

/// Stack metadata starts with this byte in the current format
/// (`DESERIALIZE_START` in `itemstackmetadata.cpp`).
const META_START: u8 = 0x01;
/// Between a metadata key and its value (`DESERIALIZE_KV_DELIM`).
const META_KV: u8 = 0x02;
/// After a metadata value (`DESERIALIZE_PAIR_DELIM`).
const META_PAIR: u8 = 0x03;

/// A stack of items in one inventory slot. An empty slot is a stack with no
/// name and a count of 0 ([`ItemStack::empty`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ItemStack {
    /// The item's registered name, such as `default:dirt`.
    pub name: String,
    /// How many. Tools are always 1 (the server sends them so; Luanti's
    /// client also forces it from the definitions, which this does not read).
    pub count: u16,
    /// Tool wear, 0 to 65535 (0 is new).
    pub wear: u16,
    /// Per-stack metadata, such as a book's text.
    pub metadata: BTreeMap<String, Vec<u8>>,
}

impl ItemStack {
    /// An empty slot.
    pub fn empty() -> Self {
        Self::default()
    }

    /// A stack with no metadata or wear.
    pub fn new(name: impl Into<String>, count: u16) -> Self {
        Self {
            name: name.into(),
            count,
            ..Self::default()
        }
    }

    /// Whether the slot holds nothing.
    pub fn is_empty(&self) -> bool {
        self.name.is_empty() || self.count == 0
    }

    /// The item string as the server writes it (`ItemStack::serialize`),
    /// for tests and fake servers. An empty stack is the empty string.
    pub fn to_item_string(&self) -> Vec<u8> {
        let mut out = Vec::new();
        if self.is_empty() {
            return out;
        }
        json_string_if_needed(self.name.as_bytes(), &mut out);
        let parts = if !self.metadata.is_empty() {
            4
        } else if self.wear != 0 {
            3
        } else if self.count != 1 {
            2
        } else {
            1
        };
        if parts >= 2 {
            out.extend_from_slice(format!(" {}", self.count).as_bytes());
        }
        if parts >= 3 {
            out.extend_from_slice(format!(" {}", self.wear).as_bytes());
        }
        if parts >= 4 {
            let mut meta = vec![META_START];
            for (k, v) in &self.metadata {
                meta.extend_from_slice(k.as_bytes());
                meta.push(META_KV);
                meta.extend_from_slice(v);
                meta.push(META_PAIR);
            }
            out.push(b' ');
            json_string_if_needed(&meta, &mut out);
        }
        out
    }

    /// Parses an item string, as in `Item default:dirt 5 0 ...` after the
    /// word `Item `. Mirrors `ItemStack::deSerialize` (current format only);
    /// where Luanti only warns about a bad stack size, this does too and
    /// uses 1.
    pub fn parse(s: &[u8]) -> Result<Self, WireError> {
        let mut c = Cursor::new(s);
        let name = c.json_string_if_needed()?;
        // after the name: the end, or one space (anything else is an error)
        match c.next() {
            None | Some(b' ') => {}
            Some(_) => return Err(WireError::Invalid),
        }
        if matches!(
            name.as_slice(),
            b"MaterialItem"
                | b"MaterialItem2"
                | b"MaterialItem3"
                | b"MBOItem"
                | b"node"
                | b"NodeItem"
                | b"craft"
                | b"CraftItem"
                | b"tool"
                | b"ToolItem"
        ) {
            return Err(WireError::UnsupportedVersion);
        }
        let mut stack = Self {
            name: String::from_utf8_lossy(&name).into_owned(),
            count: 1,
            ..Self::default()
        };
        'fields: {
            let count_str = c.until(b' ');
            if count_str.is_empty() {
                break 'fields;
            }
            // a full-string integer, else Luanti keeps 1 and warns
            if let Some(n) = parse_c_long(count_str) {
                stack.count = n as u16;
            }
            let wear_str = c.until(b' ');
            if wear_str.is_empty() {
                break 'fields;
            }
            stack.wear = parse_c_int(wear_str).ok_or(WireError::Invalid)? as u16;
            stack.metadata = parse_metadata(&c.json_string_if_needed()?);
        }
        if stack.name.is_empty() || stack.count == 0 {
            return Ok(Self::empty());
        }
        Ok(stack)
    }
}

/// `serializeJsonString`: a quoted string with escapes.
fn json_string(bytes: &[u8], out: &mut Vec<u8>) {
    out.push(b'"');
    for &c in bytes {
        match c {
            b'"' => out.extend_from_slice(br#"\""#),
            b'\\' => out.extend_from_slice(br"\\"),
            0x08 => out.extend_from_slice(br"\b"),
            0x0c => out.extend_from_slice(br"\f"),
            b'\n' => out.extend_from_slice(br"\n"),
            b'\r' => out.extend_from_slice(br"\r"),
            b'\t' => out.extend_from_slice(br"\t"),
            c if c < 32 || c == 127 => {
                out.extend_from_slice(format!("\\u00{c:02x}").as_bytes());
            }
            c => out.push(c),
        }
    }
    out.push(b'"');
}

/// `serializeJsonStringIfNeeded`.
fn json_string_if_needed(bytes: &[u8], out: &mut Vec<u8>) {
    if bytes
        .iter()
        .any(|&c| c <= 0x1f || c >= 0x7f || c == b' ' || c == b'"')
    {
        json_string(bytes, out);
    } else {
        out.extend_from_slice(bytes);
    }
}

/// `strtol` on a whole string: optional sign and digits, nothing else.
fn parse_c_long(s: &[u8]) -> Option<i64> {
    let text = std::str::from_utf8(s).ok()?;
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // overflow clamps like strtol does
    Some(text.parse::<i64>().unwrap_or(if text.starts_with('-') {
        i64::MIN
    } else {
        i64::MAX
    }))
}

/// `stoi`: like [`parse_c_long`], but an invalid or out-of-range number is an
/// error (`std::invalid_argument` and `std::out_of_range`).
fn parse_c_int(s: &[u8]) -> Option<i32> {
    i32::try_from(parse_c_long(s)?).ok()
}

/// Metadata in `\x01 key \x02 value \x03 key \x02 value \x03` form, or an
/// old plain string, which becomes the value of the empty key.
/// (`ItemStackMetadata::deSerialize`.)
fn parse_metadata(raw: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut map = BTreeMap::new();
    if raw.is_empty() {
        return map;
    }
    if raw[0] != META_START {
        map.insert(String::new(), raw.to_vec());
        return map;
    }
    let mut rest = &raw[1..];
    while !rest.is_empty() {
        let (key, after) = split_at_byte(rest, META_KV);
        let (value, after) = split_at_byte(after, META_PAIR);
        map.insert(String::from_utf8_lossy(key).into_owned(), value.to_vec());
        rest = after;
    }
    map
}

/// `Strfnd::next`: text up to the delimiter, and what follows it. A missing
/// delimiter takes everything.
fn split_at_byte(s: &[u8], delimiter: u8) -> (&[u8], &[u8]) {
    match s.iter().position(|&b| b == delimiter) {
        Some(i) => (&s[..i], &s[i + 1..]),
        None => (s, &[]),
    }
}

/// A reader over bytes with the few `std::istream` operations the item
/// format uses.
struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn next(&mut self) -> Option<u8> {
        let b = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    /// `getline(is, s, delimiter)`: up to the delimiter, which is consumed.
    fn until(&mut self, delimiter: u8) -> &'a [u8] {
        let rest = &self.data[self.pos..];
        let (head, _) = split_at_byte(rest, delimiter);
        self.pos = (self.pos + head.len() + 1).min(self.data.len());
        head
    }

    /// `deSerializeJsonStringIfNeeded`: a quoted string with escapes, or a
    /// bare word up to a space (which stays unread).
    fn json_string_if_needed(&mut self) -> Result<Vec<u8>, WireError> {
        match self.data.get(self.pos) {
            None => Ok(Vec::new()),
            Some(b'"') => self.json_string(),
            Some(_) => {
                let rest = &self.data[self.pos..];
                let len = rest.iter().position(|&b| b == b' ').unwrap_or(rest.len());
                self.pos += len;
                Ok(rest[..len].to_vec())
            }
        }
    }

    /// `deSerializeJsonString`.
    fn json_string(&mut self) -> Result<Vec<u8>, WireError> {
        // skip the opening quote
        self.pos += 1;
        let mut out = Vec::new();
        loop {
            let c = self.next().ok_or(WireError::Truncated)?;
            match c {
                b'"' => return Ok(out),
                b'\\' => match self.next().ok_or(WireError::Truncated)? {
                    b'b' => out.push(0x08),
                    b'f' => out.push(0x0c),
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'u' => {
                        let mut v = 0u32;
                        for _ in 0..4 {
                            let d = self.next().ok_or(WireError::Truncated)?;
                            let d = (d as char).to_digit(16).ok_or(WireError::Invalid)?;
                            v = v << 4 | d;
                        }
                        // Luanti keeps the low byte: it only writes ASCII
                        out.push(v as u8);
                    }
                    other => out.push(other),
                },
                other => out.push(other),
            }
        }
    }
}

/// One named list in an inventory, such as the player's `main`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct InventoryList {
    /// The list's name.
    pub name: String,
    /// How many slots make a row, for display. 0 if the game did not say.
    pub width: u32,
    /// The slots, in order; empty ones are [`ItemStack::empty`].
    pub items: Vec<ItemStack>,
}

/// A set of named lists: what the server tells a player about their own
/// inventory.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Inventory {
    lists: Vec<InventoryList>,
}

impl Inventory {
    /// An inventory with no lists.
    pub fn new() -> Self {
        Self::default()
    }

    /// Every list, in the server's order.
    pub fn lists(&self) -> &[InventoryList] {
        &self.lists
    }

    /// The list called `name`.
    pub fn list(&self, name: &str) -> Option<&InventoryList> {
        self.lists.iter().find(|l| l.name == name)
    }

    /// The stack in slot `index` of list `name`, if both exist.
    pub fn item(&self, name: &str, index: usize) -> Option<&ItemStack> {
        self.list(name)?.items.get(index)
    }

    /// A list, added or replaced. For building inventories in tests.
    pub fn set_list(&mut self, list: InventoryList) {
        match self.lists.iter_mut().find(|l| l.name == list.name) {
            Some(slot) => *slot = list,
            None => self.lists.push(list),
        }
    }

    /// The text a server sends for the whole inventory
    /// (`Inventory::serialize`, not incremental), for tests and fake
    /// servers.
    pub fn serialize(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for list in &self.lists {
            out.extend_from_slice(format!("List {} {}\n", list.name, list.items.len()).as_bytes());
            out.extend_from_slice(format!("Width {}\n", list.width).as_bytes());
            for item in &list.items {
                if item.is_empty() {
                    out.extend_from_slice(b"Empty\n");
                } else {
                    out.extend_from_slice(b"Item ");
                    out.extend_from_slice(&item.to_item_string());
                    out.push(b'\n');
                }
            }
            out.extend_from_slice(b"EndInventoryList\n");
        }
        out.extend_from_slice(b"EndInventory\n");
        out
    }

    /// Applies what the server sent (`Inventory::deSerialize`): lists it
    /// names replace the old ones, lists it leaves out are removed, and
    /// `KeepList` and `Keep` lines keep what is already there. On an error
    /// the inventory is left as it was (Luanti would be left half updated).
    pub fn update(&mut self, data: &[u8]) -> Result<(), WireError> {
        self.update_prefix(data).map(|_| ())
    }

    /// Like [`update`](Self::update), for an inventory that is followed by
    /// other data (node metadata embeds one): returns how many bytes the
    /// inventory took, through its `EndInventory` line.
    pub fn update_prefix(&mut self, data: &[u8]) -> Result<usize, WireError> {
        let mut new_lists: Vec<InventoryList> = Vec::new();
        let mut lines = Lines { data, pos: 0 };
        loop {
            // running out of lines before the end marker is an error
            let line = lines.next().ok_or(WireError::Truncated)?;
            let (word, rest) = split_at_byte(line, b' ');
            match word {
                b"EndInventory" | b"end" => {
                    self.lists = new_lists;
                    return Ok(lines.consumed());
                }
                b"List" => {
                    let (name, size) = split_at_byte(rest, b' ');
                    let size = parse_list_size(size)?;
                    let name = String::from_utf8_lossy(name).into_owned();
                    let old = self.list(&name);
                    new_lists.push(parse_list(&mut lines, name, size, old)?);
                }
                b"KeepList" => {
                    let (name, _) = split_at_byte(rest, b' ');
                    let name = String::from_utf8_lossy(name);
                    // a list that is not there is only logged by Luanti
                    if let Some(list) = self.list(&name) {
                        new_lists.push(list.clone());
                    }
                }
                _ => {}
            }
        }
    }
}

/// Lines split on newlines (a `getline` loop), remembering how far it got.
struct Lines<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Iterator for Lines<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        if self.pos > self.data.len() {
            return None;
        }
        let rest = &self.data[self.pos..];
        let len = rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
        self.pos += len + 1;
        Some(&rest[..len])
    }
}

impl Lines<'_> {
    /// Bytes read so far, not counting a newline that was never there.
    fn consumed(&self) -> usize {
        self.pos.min(self.data.len())
    }
}

/// `iss >> listsize`: an unsigned number after any spaces.
fn parse_list_size(s: &[u8]) -> Result<u32, WireError> {
    let text = std::str::from_utf8(s).map_err(|_| WireError::Invalid)?;
    let n: u32 = text
        .trim_start()
        .split(' ')
        .next()
        .unwrap_or("")
        .parse()
        .map_err(|_| WireError::Invalid)?;
    if n > MAX_LIST_SIZE {
        return Err(WireError::TooLarge);
    }
    Ok(n)
}

/// `InventoryList::deSerialize`. `old` supplies the items `Keep` refers to.
fn parse_list<'a>(
    lines: &mut impl Iterator<Item = &'a [u8]>,
    name: String,
    size: u32,
    old: Option<&InventoryList>,
) -> Result<InventoryList, WireError> {
    let size = size as usize;
    let mut list = InventoryList {
        name,
        width: 0,
        items: Vec::new(),
    };
    for _ in 0..size {
        list.items.push(ItemStack::empty());
    }
    let mut next = 0usize;
    loop {
        let line = lines.next().ok_or(WireError::Truncated)?;
        let (word, rest) = split_at_byte(line, b' ');
        match word {
            b"EndInventoryList" | b"end" => {
                // slots the server did not mention are cleared
                for slot in list.items.iter_mut().skip(next) {
                    *slot = ItemStack::empty();
                }
                return Ok(list);
            }
            b"Width" => {
                list.width = std::str::from_utf8(rest)
                    .ok()
                    .and_then(|t| t.trim_start().split(' ').next()?.parse().ok())
                    .ok_or(WireError::Invalid)?;
            }
            b"Item" | b"Empty" => {
                // "too many items"
                let slot = list.items.get_mut(next).ok_or(WireError::Invalid)?;
                if word == b"Item" {
                    *slot = ItemStack::parse(rest)?;
                }
                next += 1;
            }
            b"Keep" => {
                if let (Some(item), Some(slot)) = (
                    old.and_then(|o| o.items.get(next)),
                    list.items.get_mut(next),
                ) {
                    *slot = item.clone();
                }
                next += 1;
            }
            _ => {}
        }
    }
}

/// Which inventory an action refers to (`InventoryLocation`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum InventoryLocation {
    /// The player doing the action.
    CurrentPlayer,
    /// A named player's inventory.
    Player(String),
    /// A node's inventory (a chest or furnace), by position.
    NodeMeta(V3s16),
    /// A detached inventory a mod created, by name.
    Detached(String),
}

impl InventoryLocation {
    /// The text form used in actions (`InventoryLocation::serialize`).
    pub fn to_text(&self) -> String {
        match self {
            Self::CurrentPlayer => "current_player".into(),
            Self::Player(name) => format!("player:{name}"),
            Self::NodeMeta(p) => format!("nodemeta:{},{},{}", p.x, p.y, p.z),
            Self::Detached(name) => format!("detached:{name}"),
        }
    }
}

/// A change to an inventory that a client asks the server for
/// (`TOSERVER_INVENTORY_ACTION`). The server decides whether it happens and
/// answers with the new inventory.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum InventoryAction {
    /// Move `count` items between two exact slots (swapping or stacking as
    /// the server's rules say). A count of 0 means the whole stack.
    Move {
        /// How many.
        count: u16,
        /// The source inventory.
        from: InventoryLocation,
        /// The source list.
        from_list: String,
        /// The source slot.
        from_index: u32,
        /// The destination inventory.
        to: InventoryLocation,
        /// The destination list.
        to_list: String,
        /// The destination slot.
        to_index: u32,
    },
    /// Like [`InventoryAction::Move`], but the server picks a slot in the
    /// destination list (shift-click).
    MoveSomewhere {
        /// How many.
        count: u16,
        /// The source inventory.
        from: InventoryLocation,
        /// The source list.
        from_list: String,
        /// The source slot.
        from_index: u32,
        /// The destination inventory.
        to: InventoryLocation,
        /// The destination list.
        to_list: String,
    },
    /// Throw `count` items out of a slot into the world (0 is the whole
    /// stack).
    Drop {
        /// How many.
        count: u16,
        /// The inventory.
        from: InventoryLocation,
        /// The list.
        from_list: String,
        /// The slot.
        from_index: u32,
    },
    /// Craft: take the result of the `craft` list's recipe `count` times
    /// (0 is as many as the ingredients allow).
    Craft {
        /// How many.
        count: u16,
        /// The inventory with the `craft` and `craftpreview` lists.
        craft_inv: InventoryLocation,
    },
}

impl InventoryAction {
    /// The text the server parses (`serialize` in `inventorymanager.h`).
    /// Fails if a list name could not be told apart from the fields around
    /// it (empty, or containing a space or newline).
    pub fn to_bytes(&self) -> Result<Vec<u8>, WireError> {
        let word_ok = |w: &str| !w.is_empty() && !w.contains([' ', '\n']);
        let loc_ok = |l: &InventoryLocation| match l {
            InventoryLocation::Player(n) | InventoryLocation::Detached(n) => word_ok(n),
            _ => true,
        };
        let text = match self {
            Self::Move {
                count,
                from,
                from_list,
                from_index,
                to,
                to_list,
                to_index,
            } if word_ok(from_list) && word_ok(to_list) && loc_ok(from) && loc_ok(to) => {
                format!(
                    "Move {count} {} {from_list} {from_index} {} {to_list} {to_index}",
                    from.to_text(),
                    to.to_text()
                )
            }
            Self::MoveSomewhere {
                count,
                from,
                from_list,
                from_index,
                to,
                to_list,
            } if word_ok(from_list) && word_ok(to_list) && loc_ok(from) && loc_ok(to) => {
                format!(
                    "MoveSomewhere {count} {} {from_list} {from_index} {} {to_list}",
                    from.to_text(),
                    to.to_text()
                )
            }
            Self::Drop {
                count,
                from,
                from_list,
                from_index,
            } if word_ok(from_list) && loc_ok(from) => {
                format!("Drop {count} {} {from_list} {from_index}", from.to_text())
            }
            Self::Craft { count, craft_inv } if loc_ok(craft_inv) => {
                format!("Craft {count} {}", craft_inv.to_text())
            }
            _ => return Err(WireError::Invalid),
        };
        Ok(text.into_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Rng;

    fn stack(s: &str) -> ItemStack {
        ItemStack::parse(s.as_bytes()).unwrap()
    }

    #[test]
    fn item_strings_parse_like_luanti() {
        assert_eq!(stack("default:dirt"), ItemStack::new("default:dirt", 1));
        assert_eq!(stack("default:dirt 99"), ItemStack::new("default:dirt", 99));
        let worn = stack("default:pick_steel 1 20000");
        assert_eq!((worn.count, worn.wear), (1, 20000));
        // a count of 0 or no name is an empty slot
        assert!(stack("default:dirt 0").is_empty());
        assert!(stack("").is_empty());
        // a stack size that is not a number is kept as 1 (Luanti warns)
        assert_eq!(stack("default:dirt lots").count, 1);
    }

    #[test]
    fn quoted_names_and_metadata_are_read() {
        let s = stack(
            "\"my mod:item\" 3 0 \"\\u0001description\\u0002Fancy thing\\u0003owner\\u0002bob\\u0003\"",
        );
        assert_eq!(s.name, "my mod:item");
        assert_eq!(s.metadata["description"], b"Fancy thing");
        assert_eq!(s.metadata["owner"], b"bob");
        // an old-style plain metadata string
        let s = stack("x:y 1 0 hello");
        assert_eq!(s.metadata[""], b"hello");
        // escapes in a quoted name
        assert_eq!(stack("\"a\\\"b\" 2").name, "a\"b");
    }

    #[test]
    fn bad_item_strings_are_errors() {
        assert!(ItemStack::parse(b"\"unterminated").is_err());
        assert!(ItemStack::parse(b"\"q\"junk").is_err());
        assert!(ItemStack::parse(b"x:y 1 notwear").is_err());
        assert!(ItemStack::parse(b"x:y 1 99999999999").is_err());
        assert_eq!(
            ItemStack::parse(b"MaterialItem2 1 2"),
            Err(WireError::UnsupportedVersion)
        );
        assert!(ItemStack::parse(b"\"\\u12\"").is_err());
    }

    const SAMPLE: &[u8] = b"List main 4\nWidth 2\nItem default:dirt 5\nEmpty\nItem default:pick_steel 1 100\nEmpty\nEndInventoryList\nList craft 1\nWidth 0\nEmpty\nEndInventoryList\nEndInventory\n";

    #[test]
    fn an_inventory_is_read() {
        let mut inv = Inventory::new();
        inv.update(SAMPLE).unwrap();
        assert_eq!(inv.lists().len(), 2);
        let main = inv.list("main").unwrap();
        assert_eq!((main.width, main.items.len()), (2, 4));
        assert_eq!(
            inv.item("main", 0),
            Some(&ItemStack::new("default:dirt", 5))
        );
        assert!(inv.item("main", 1).unwrap().is_empty());
        assert_eq!(inv.item("main", 2).unwrap().wear, 100);
        assert_eq!(inv.item("main", 9), None);
        assert_eq!(inv.item("nope", 0), None);
    }

    #[test]
    fn a_later_update_replaces_and_drops_lists_and_keeps_what_it_says() {
        let mut inv = Inventory::new();
        inv.update(SAMPLE).unwrap();
        // craft is not mentioned, so it goes; main keeps its second item
        inv.update(
            b"List main 4\nItem x:y 2\nKeep\nEmpty\nEmpty\nEndInventoryList\nEndInventory\n",
        )
        .unwrap();
        assert!(inv.list("craft").is_none());
        assert_eq!(inv.item("main", 0), Some(&ItemStack::new("x:y", 2)));
        // KeepList keeps a whole list
        inv.update(b"KeepList main\nList new 1\nEmpty\nEndInventoryList\nEndInventory\n")
            .unwrap();
        assert_eq!(inv.lists().len(), 2);
        assert_eq!(inv.item("main", 0), Some(&ItemStack::new("x:y", 2)));
    }

    #[test]
    fn a_short_list_clears_the_rest_and_too_many_items_fail() {
        let mut inv = Inventory::new();
        inv.update(b"List a 3\nItem q:r 1\nEndInventoryList\nEndInventory\n")
            .unwrap();
        assert!(inv.item("a", 2).unwrap().is_empty());
        assert!(
            inv.update(b"List a 1\nEmpty\nEmpty\nEndInventoryList\nEndInventory\n")
                .is_err()
        );
        // a failed update changes nothing
        assert_eq!(inv.item("a", 0), Some(&ItemStack::new("q:r", 1)));
    }

    #[test]
    fn unterminated_or_oversized_inventories_are_errors() {
        let mut inv = Inventory::new();
        for cut in 0..SAMPLE.len() - 1 {
            // every cut short of the end marker fails (or ends at a
            // line break just before it, which is still unterminated)
            let r = inv.update(&SAMPLE[..cut]);
            if !SAMPLE[..cut].ends_with(b"EndInventory\n") {
                assert!(r.is_err(), "cut at {cut}");
            }
        }
        assert_eq!(
            inv.update(b"List big 4000000000\nEndInventoryList\nEndInventory\n"),
            Err(WireError::TooLarge)
        );
        assert!(inv.update(b"List a x\nEndInventory\n").is_err());
        assert!(inv.update(b"").is_err());
    }

    #[test]
    fn item_strings_and_inventories_round_trip() {
        let mut worn = ItemStack::new("my mod:tool", 1);
        worn.wear = 300;
        worn.metadata
            .insert("description".into(), b"A \"fine\" tool\n".to_vec());
        worn.metadata.insert("k".into(), vec![0, 1, 2, 255]);
        for s in [
            ItemStack::new("default:dirt", 1),
            ItemStack::new("default:dirt", 99),
            worn.clone(),
        ] {
            assert_eq!(ItemStack::parse(&s.to_item_string()).unwrap(), s);
        }
        let mut inv = Inventory::new();
        inv.set_list(InventoryList {
            name: "main".into(),
            width: 8,
            items: vec![worn, ItemStack::empty(), ItemStack::new("a:b", 3)],
        });
        let mut back = Inventory::new();
        back.update(&inv.serialize()).unwrap();
        assert_eq!(back, inv);
    }

    #[test]
    fn a_prefix_reports_where_the_inventory_ended() {
        let mut inv = Inventory::new();
        let mut data = SAMPLE.to_vec();
        data.extend_from_slice(b"trailing");
        assert_eq!(inv.update_prefix(&data), Ok(SAMPLE.len()));
        // without a final newline, it ends at the end of the data
        let bare = &SAMPLE[..SAMPLE.len() - 1];
        assert_eq!(inv.update_prefix(bare), Ok(bare.len()));
    }

    #[test]
    fn random_garbage_never_panics() {
        let mut rng = Rng::new(0x1_4e17_0000_0003);
        let mut inv = Inventory::new();
        for i in 0..3000 {
            let mut data = if i % 2 == 0 {
                SAMPLE.to_vec()
            } else {
                rng.bytes(200)
            };
            if !data.is_empty() {
                for _ in 0..3 {
                    let at = rng.below(data.len());
                    data[at] = rng.next() as u8;
                }
            }
            let _ = inv.update(&data);
            let _ = ItemStack::parse(&data);
        }
    }

    #[test]
    fn actions_serialize_as_luanti_writes_them() {
        let main = || "main".to_string();
        let me = InventoryLocation::CurrentPlayer;
        assert_eq!(
            InventoryAction::Move {
                count: 3,
                from: me.clone(),
                from_list: main(),
                from_index: 0,
                to: InventoryLocation::NodeMeta(V3s16 { x: 1, y: -2, z: 3 }),
                to_list: "main".into(),
                to_index: 5,
            }
            .to_bytes()
            .unwrap(),
            b"Move 3 current_player main 0 nodemeta:1,-2,3 main 5"
        );
        assert_eq!(
            InventoryAction::MoveSomewhere {
                count: 0,
                from: InventoryLocation::Player("bob".into()),
                from_list: main(),
                from_index: 2,
                to: InventoryLocation::Detached("trash".into()),
                to_list: "main".into(),
            }
            .to_bytes()
            .unwrap(),
            b"MoveSomewhere 0 player:bob main 2 detached:trash main"
        );
        assert_eq!(
            InventoryAction::Drop {
                count: 1,
                from: me.clone(),
                from_list: main(),
                from_index: 7
            }
            .to_bytes()
            .unwrap(),
            b"Drop 1 current_player main 7"
        );
        assert_eq!(
            InventoryAction::Craft {
                count: 1,
                craft_inv: me.clone()
            }
            .to_bytes()
            .unwrap(),
            b"Craft 1 current_player"
        );
        // a list name that would break the line apart is refused
        assert!(
            InventoryAction::Drop {
                count: 1,
                from: me,
                from_list: "a b".into(),
                from_index: 0
            }
            .to_bytes()
            .is_err()
        );
    }
}
