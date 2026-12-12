//! Valid input for each target.

use ferris_luanti::proto::compress::{zlib_compress, zstd_compress};
use ferris_luanti::proto::map::{MapBlock, Node};
use ferris_luanti::proto::message::{AddedObject, ChatKind, ObjectMessage, ToClient};
use ferris_luanti::proto::nodemeta::NodeMetadata;
use ferris_luanti::proto::object::{ObjectCommand, ObjectInit};
use ferris_luanti::proto::transport::packet::{Body, Control, Packet};
use ferris_luanti::proto::wire::{V3f, V3s16};
use ferris_luanti::viewer::link::{Control as Handed, Hello, Menu, Moves, Status, ToBot, ToViewer};
use ferris_luanti_render::image::Image;

pub(crate) fn packets() -> Vec<Vec<u8>> {
    let packet = |body| {
        Packet {
            peer_id: 2,
            channel: 0,
            body,
        }
        .encode()
    };
    let reliable = |seqnum, inner| Body::Reliable {
        seqnum,
        inner: Box::new(inner),
    };
    let split = |chunk_num| Body::Split {
        seqnum: 65500,
        chunk_count: 3,
        chunk_num,
        data: vec![7; 40],
    };
    vec![
        packet(Body::Control(Control::Ack(5))),
        packet(Body::Control(Control::SetPeerId(2))),
        packet(Body::Control(Control::Ping)),
        packet(Body::Control(Control::Disconnect)),
        packet(Body::Original(messages().remove(0))),
        packet(reliable(65500, Body::Original(vec![0, 1, 2, 3]))),
        packet(reliable(65501, split(0))),
        packet(split(2)),
    ]
}

fn at(x: i16, y: i16, z: i16) -> V3s16 {
    V3s16 { x, y, z }
}

fn vector() -> V3f {
    V3f {
        x: 1.0,
        y: 2.0,
        z: 3.0,
    }
}

pub(crate) fn blocks() -> Vec<Vec<u8>> {
    let mut meta = NodeMetadata::default();
    meta.fields.insert("text".into(), b"hello".to_vec());
    meta.fields.insert("formspec".into(), b"size[2,2]".to_vec());
    let mut with_meta = MapBlock::filled(Node::new(3));
    with_meta.set_node(at(1, 2, 3), Node::new(9));
    with_meta.set_metadata(at(1, 2, 3), meta);
    vec![
        MapBlock::filled(Node::new(0)).encode_network(),
        MapBlock::filled(Node::new(300)).encode_network(),
        with_meta.encode_network(),
    ]
}

pub(crate) fn metas() -> Vec<Vec<u8>> {
    // the metadata of a block, after its nodes
    blocks()
        .into_iter()
        .map(|block| block[block.len() / 2..].to_vec())
        .collect()
}

pub(crate) fn inventories() -> Vec<Vec<u8>> {
    let text = "List main 3\nWidth 0\nItem default:stone 5\nEmpty\n\
        Item default:pick_steel 1 1000 \u{1}meta\u{2}key\u{3}value\u{2}\nEndInventoryList\n\
        List craft 1\nWidth 3\nEmpty\nEndInventoryList\nEndInventory\n";
    vec![
        text.as_bytes().to_vec(),
        b"List main 1\nWidth 0\nEmpty\nEndInventoryList\n".to_vec(),
        b"default:pick_steel 1 1000".to_vec(),
        b"\"quoted name\" 3 0 \"{\\\"a\\\":1}\"".to_vec(),
    ]
}

pub(crate) fn objects() -> Vec<Vec<u8>> {
    let init = ObjectInit {
        name: "mod:thing".into(),
        is_player: false,
        id: 4,
        position: vector(),
        rotation: vector(),
        hp: 10,
        messages: vec![ObjectCommand::SetProperties(Box::default()).encode()],
    };
    let mut seeds = vec![init.encode().unwrap_or_default()];
    seeds.push(ObjectCommand::SetProperties(Box::default()).encode());
    seeds.push(ObjectCommand::Punched { hp: 5 }.encode());
    seeds
}

pub(crate) fn messages() -> Vec<Vec<u8>> {
    let sent = |message: ToClient| message.encode().unwrap_or_default();
    let block = MapBlock::filled(Node::new(3)).encode_network();
    let object = ObjectInit {
        name: "ada".into(),
        is_player: true,
        id: 7,
        position: vector(),
        rotation: vector(),
        hp: 20,
        messages: Vec::new(),
    };
    vec![
        sent(ToClient::ChatMessage {
            kind: ChatKind::Normal,
            sender: "bob".into(),
            message: "hello \x1b(c@red)there".into(),
            timestamp: 0,
        }),
        sent(ToClient::AddNode {
            pos: at(1, 2, 3),
            node: Node::new(5),
            keep_metadata: false,
        }),
        sent(ToClient::RemoveNode { pos: at(1, 2, 3) }),
        sent(ToClient::BlockData {
            pos: at(0, 0, 0),
            data: block,
        }),
        sent(ToClient::Inventory {
            data: inventories().remove(0),
            skip_wield_anim: false,
        }),
        sent(ToClient::InventoryFormspec(
            "formspec_version[4]size[8,8]list[current_player;main;0,0;4,2;]".into(),
        )),
        sent(ToClient::ShowFormspec {
            formspec: "size[4,4]field[0,0;2,1;a;b;c]button_exit[0,2;2,1;ok;OK]".into(),
            formname: "form".into(),
        }),
        sent(ToClient::ActiveObjectRemoveAdd {
            removed: vec![3],
            added: vec![AddedObject {
                id: 7,
                kind: 101,
                init: object.encode().unwrap_or_default(),
            }],
        }),
        sent(ToClient::ActiveObjectMessages(vec![ObjectMessage {
            id: 7,
            data: ObjectCommand::Punched { hp: 5 }.encode(),
        }])),
    ]
}

/// The messages, each with its length before it.
pub(crate) fn sessions() -> Vec<Vec<u8>> {
    let all = messages();
    let listed = |messages: &[Vec<u8>]| {
        let mut data = Vec::new();
        for message in messages {
            let length = u16::try_from(message.len()).unwrap_or(u16::MAX);
            data.extend_from_slice(&length.to_be_bytes());
            data.extend_from_slice(message);
        }
        data
    };
    vec![listed(&all), listed(&all[1..3])]
}

pub(crate) fn formspecs() -> Vec<Vec<u8>> {
    [
        "formspec_version[4]size[10,9]bgcolor[#333;true]\
         container[1,1]field[0,0;3,1;name;Name;x]checkbox[0,1;c;Check;true]container_end[]\
         dropdown[1,3;3;d;a,b,c;2]scrollbar[1,5;4,0.5;horizontal;s;100]\
         textlist[0,0;3,3;t;a,b,c;1]tabheader[0,0;tabs;one,two;1]\
         table[0,0;3,3;tb;a,b,c;1]scroll_container[0,0;3,3;s;vertical]\
         button[0,0;2,1;b;B]scroll_container_end[]",
        "size[4,4]hypertext[0,0;3,3;h;<big>hi</big> <b>bold</b> <action name=a>go</action>]\
         image[0,0;1,1;a.png^[mask:b.png]item_image[0,0;1,1;default:stone]\
         list[context;main;0,0;2,2;]listring[]style[b;bgcolor=red]style_type[button;border=false]",
        "no brackets at all, and ]]] [[[ unbalanced[",
    ]
    .iter()
    .map(|text| text.as_bytes().to_vec())
    .collect()
}

pub(crate) fn texts() -> Vec<Vec<u8>> {
    vec![
        b"\x1b(c@#ff0000)red\x1b(c@white) \x1b(T@mod)Hello @1\x1bE".to_vec(),
        "plain, and \u{e9}\u{4e2d}\u{1f600}".as_bytes().to_vec(),
    ]
}

pub(crate) fn compressed() -> Vec<Vec<u8>> {
    let data = vec![42u8; 5000];
    vec![zlib_compress(&data), zstd_compress(&data)]
}

pub(crate) fn links() -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    let mut keep = |write: &dyn Fn(&mut Vec<u8>) -> std::io::Result<()>| {
        let mut frame = Vec::new();
        if write(&mut frame).is_ok() {
            frames.push(frame);
        }
    };
    keep(&|to| Hello { version: 3 }.write(to));
    keep(&|to| ToBot::Control(true).write(to));
    keep(&|to| ToBot::Move(Moves::default()).write(to));
    keep(&|to| ToBot::Chat("hello".into()).write(to));
    keep(&|to| ToViewer::Status(Status::Playing).write(to));
    keep(&|to| ToViewer::Control(Handed::Free).write(to));
    keep(&|to| ToViewer::Message(vec![1, 2, 3]).write(to));
    keep(&|to| {
        ToViewer::Form(Some(Menu::Server {
            formname: "f".into(),
            formspec: "size[1,1]".into(),
        }))
        .write(to)
    });
    keep(&|to| {
        ToViewer::File {
            sha1: [3; 20],
            data: vec![1, 2, 3],
        }
        .write(to)
    });
    frames
}

pub(crate) fn requests() -> Vec<Vec<u8>> {
    [
        r#""State""#,
        r#"{"SendChat":{"message":"hi"}}"#,
        r#"{"Walk":{"dt":0.1,"heading":90.0,"speed":1.0}}"#,
        r#"{"Pointed":{"pitch":10.0}}"#,
        r#"{"AllowControl":{"allowed":true}}"#,
        r#"{"Place":{"under":{"x":1,"y":2,"z":3},"above":{"x":1,"y":3,"z":3}}}"#,
    ]
    .iter()
    .map(|text| text.as_bytes().to_vec())
    .collect()
}

pub(crate) fn textures() -> Vec<Vec<u8>> {
    let png = Image::new(4, 4, [200, 100, 50, 255]).to_png();
    [
        "a.png",
        "a.png^[colorize:#ff0000:128",
        "a.png^[resize:8x8^[mask:a.png^[opacity:100",
    ]
    .iter()
    .map(|name| [name.as_bytes(), b"\n", &png].concat())
    .collect()
}

pub(crate) fn models() -> Vec<Vec<u8>> {
    let obj = "m.obj\nv -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n\
        vn 0 0 1\nf 1/1/1 2/2/1 3/3/1 4/4/1\n";
    let gltf = r#"m.gltf
{"asset":{"version":"2.0"},"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],
"bufferViews":[{"buffer":0,"byteLength":36}],"buffers":[{"byteLength":36}]}"#;
    vec![obj.as_bytes().to_vec(), gltf.as_bytes().to_vec()]
}

/// Some of what a real server sends, kept small.
pub(crate) fn node_defs() -> Vec<Vec<u8>> {
    vec![include_bytes!("../seeds/nodes.bin").to_vec()]
}

pub(crate) fn item_defs() -> Vec<Vec<u8>> {
    vec![include_bytes!("../seeds/items.bin").to_vec()]
}
