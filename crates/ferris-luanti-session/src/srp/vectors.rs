//! Known-answer vectors for SRP, produced by compiling Luanti's own
//! `src/util/srp.cpp` (unmodified, with stand-in headers for its config and
//! SHA-256 wrapper) and running it with fixed secrets, using
//! `tools/srp-oracle`. They are outputs of the real implementation, not of
//! Ferris Luanti's.
//!
//! Every field is lower-case hex. `name` is the player name as the client has
//! it; the verifier and `x` use its lower-case form.

/// One run of Luanti's SRP client and server with fixed secrets.
pub struct Vector {
    pub label: &'static str,
    pub name: &'static str,
    pub password_hex: &'static str,
    pub salt: &'static str,
    /// Client secret `a`.
    pub a: &'static str,
    /// Server secret `b`.
    pub b: &'static str,
    /// Verifier `v`.
    pub v: &'static str,
    /// Client public value `A`.
    pub big_a: &'static str,
    /// Server public value `B`.
    pub big_b: &'static str,
    /// Client proof `M`.
    pub m: &'static str,
    /// Session key `K`.
    pub k: &'static str,
    /// Server proof `H(A | M | K)`.
    pub hamk: &'static str,
}

pub const VECTORS: &[Vector] = &[
    Vector {
        label: "mixed_case_name",
        name: "Alice",
        password_hex: "70617373776f7264313233",
        salt: "00070e151c232a31383f464d545b6269",
        a: "11181f262d343b424950575e656c737a81888f969da4abb2b9c0c7ced5dce3ea",
        b: "80878e959ca3aab1b8bfc6cdd4dbe2e9f0f7fe050c131a21282f363d444b5259",
        v: concat!(
            "49b233bbe25aa5de6177ed692581b73e9217f65dab93c0996af2655f652676063e6fd79e64939142ad27353337a331b4",
            "f41258f6a71e841142b94985d353e8018d320adeb08ae23cec393fdfcec682ecc95b190bed9f9c98c2e29a4921e35fa0",
            "e2c7286569e5849f6145c45e1d6e2e7c46c14c29b648ebab137771956c852faf75e2afe76f1f65f80522d953cd6e9aeb",
            "1663b4c3b3f4617e2978ebc1abb021e3b7f71e297dc91cb05783b6e1ac5f36feb2082194acc75b4b9ef49e32a3587f42",
            "a21bccfb1ffbff689796f3ac9977004d02850d3e2efd596d77e1e57a962f8a68b437dcd2dd8542a63cf3002915932b19",
            "e3eae9de5b208b4add23ec6bc1938e5b",
        ),
        big_a: concat!(
            "0c94283d9e1505d506878e8a17b139c281a2b4ed8884f6183d94250d2ae68492bfa3677a8cf47d32d7b6254f4480935b",
            "68d17690c530a017b70639e08cfaad103141c5357b7521aadd2297c06e53916707aeb1212ec398abe4ff46e8df10dc04",
            "9ac0a29b2647f7d4f7f6a3fa266eb965b566d6c1e54e8dae9a5b233cf942bad7ba43f776a59cfc1388841ddaed0680f6",
            "f0751d6bcc04a228ee6605319db79e052a22390958fa00441cd462fd5abb54df9dbe22e9c3deca89c87116c51cd8b11a",
            "e28a4c08b3e49cb9b1ec677811891893401b8372f8bd53be774bb98953ebd4b6a153b0d55ffaed890957683b887cf0be",
            "93b2f87890f2f30a137825e4778257bd",
        ),
        big_b: concat!(
            "47b4986e302deacce82ae65270b895ce488efc0dce6abda9e0b265a007f3d85853607ec3759d8db46a78faa281d2e049",
            "9d59dc36e96268c8c16f5f07637521caff6bb6f728708c48e48deb8e821a7b5fbc2c965e97ec9cfd4b4b180c4c2118b5",
            "4c6b1f559f4553ceb6dd52991d839f47ebb12645e4e8caec08bfe6693f0317160618efe1dda2f876cd4de994ec20edd4",
            "d1e03f76339949e23825dc6061ef570736c9b8b25f662a2b5e20dbf6ab1f27e8de50eb03e1cdcdf5f60f3bd3f6f323ef",
            "174bdbcfb70f84505dcbd257e977e306dc4409f0bb411d50b9dc796bd7a1868bcc082e16177c7b471e86d5a7b77318ee",
            "d8cb326380a17f9b2f0128d026b45b21",
        ),
        m: "80cbfa06ea6326098c83562263767b0a9a59218f06b39777a1d7018e067b61d9",
        k: "ea56e885ff9e776d0b291c559621e6970f0059c414ff4ba8d9c126f87960724f",
        hamk: "387ac8460dd37f77153e3c78b5284430f53102dc376b74192b4c9a1a15676989",
    },
    Vector {
        label: "empty_password",
        name: "bob",
        password_hex: "",
        salt: "00070e151c232a31383f464d545b6269",
        a: "11181f262d343b424950575e656c737a81888f969da4abb2b9c0c7ced5dce3ea",
        b: "80878e959ca3aab1b8bfc6cdd4dbe2e9f0f7fe050c131a21282f363d444b5259",
        v: concat!(
            "aa39431b6e0a6fb8b2b487ee3f1390922de69ca29c0765c0960b4063b5d0227a026b6d2bed59a329fd98c522fee265ea",
            "985a40b807e592c482d1357e0be3177ce0fd70723a1f56908f16a91701c81d6cedc08cf3252b3a055c81fdb176474cad",
            "7247236bd9fb493bcd760027cf4ad7a03faedd9d99d91bd5f89c3ae4afb8aaec592e515a85a94f6fe8f4ae5143b68c90",
            "49fb474dd546c12f9f7618d8d19dbaaa53ce6f4be7832a97b9b405f017a0cc2daf415a47204a2d0bb85f71f2a33159cf",
            "7f8329ee2344213c90a8fb211b3b4b9f6b734fed6044fd235f0e736923a213f71a12d7293ae6c46c680ffc1fd1e248e0",
            "fb70cf1bea27d3af2b3acfe921180524",
        ),
        big_a: concat!(
            "0c94283d9e1505d506878e8a17b139c281a2b4ed8884f6183d94250d2ae68492bfa3677a8cf47d32d7b6254f4480935b",
            "68d17690c530a017b70639e08cfaad103141c5357b7521aadd2297c06e53916707aeb1212ec398abe4ff46e8df10dc04",
            "9ac0a29b2647f7d4f7f6a3fa266eb965b566d6c1e54e8dae9a5b233cf942bad7ba43f776a59cfc1388841ddaed0680f6",
            "f0751d6bcc04a228ee6605319db79e052a22390958fa00441cd462fd5abb54df9dbe22e9c3deca89c87116c51cd8b11a",
            "e28a4c08b3e49cb9b1ec677811891893401b8372f8bd53be774bb98953ebd4b6a153b0d55ffaed890957683b887cf0be",
            "93b2f87890f2f30a137825e4778257bd",
        ),
        big_b: concat!(
            "842ca25e03e0e824f2e6695300bfbec3ddd0bd063dce88d302e73be4aa5bbbfc749a3405770d27298c4e3194ed607846",
            "c13b5db02d28b244cdda61bf0851c5dd965e13cef42563492dbb2e509868648ebbc3a76571b6934240225a1640419d3d",
            "3110771de725a9ad007b06a050439d02fc1fff53cbb21525665a5b67533b552fe006e73b1c004e2f8f665ab437c536f3",
            "aeb3e153b58071f71f76dd5c076c137a2cf83559df3d6ac1753e43845347363d14c4460913de0877f7e5d47e27a73d7a",
            "7fa534c3c9db0768427e5f12ff3f84814ce9980dd3797c119e3b5dd5aa5c72674e30577e99674a5e4c789a74e425d463",
            "4b1c74414d8b0e9e329e4ee13a86497d",
        ),
        m: "36369b8db102233e48b063acc0b0c68e6f7eff0915a5bdf46c431c78f1de7fe5",
        k: "71ac34d5a4c0de37f720525f0064358c3ec591d772ce8830a8ca53a4b9d61e49",
        hamk: "8def3dee3680f527b13f5ca9c687ba32df14c154b61da093960844bf9ccb2901",
    },
    Vector {
        label: "legacy_style_password",
        name: "Carol_X",
        password_hex: "387833516d326e375a713172597750704c30634b357339764234453d",
        salt: "00070e151c232a31383f464d545b6269",
        a: "11181f262d343b424950575e656c737a81888f969da4abb2b9c0c7ced5dce3ea",
        b: "80878e959ca3aab1b8bfc6cdd4dbe2e9f0f7fe050c131a21282f363d444b5259",
        v: concat!(
            "71346c5cb9bc2d26ea851dc6333a52f45829cdc2e18de5fcd12634b5979bf87735a5a80f9618e67aca89a25b0f29ac5b",
            "cdee6db1b0b0bc6fd30098467e5708db1917f0e199de181c8b3973cd491766994c3142e01698d0050955525614a0bf93",
            "499d3e4953e77278266c57b2d83cacdcca28cdb91e7bda8584aafa9499d09fcf1cd1752230f051c81a7a4a18e9e0f9b9",
            "0da45d5272a349de97f9da98bad42fc77c0522b406332b1bf2114dc98f7206e8a502f004fb683d5cf38c477ce97d59a5",
            "3a412aca6dcee2a20111befdeebcca5cceda1a426892157db1cdbef4346805cb32d7c276ce28395362687805ffeb1cc6",
            "e3357e07340201aa6c97637b605a620c",
        ),
        big_a: concat!(
            "0c94283d9e1505d506878e8a17b139c281a2b4ed8884f6183d94250d2ae68492bfa3677a8cf47d32d7b6254f4480935b",
            "68d17690c530a017b70639e08cfaad103141c5357b7521aadd2297c06e53916707aeb1212ec398abe4ff46e8df10dc04",
            "9ac0a29b2647f7d4f7f6a3fa266eb965b566d6c1e54e8dae9a5b233cf942bad7ba43f776a59cfc1388841ddaed0680f6",
            "f0751d6bcc04a228ee6605319db79e052a22390958fa00441cd462fd5abb54df9dbe22e9c3deca89c87116c51cd8b11a",
            "e28a4c08b3e49cb9b1ec677811891893401b8372f8bd53be774bb98953ebd4b6a153b0d55ffaed890957683b887cf0be",
            "93b2f87890f2f30a137825e4778257bd",
        ),
        big_b: concat!(
            "2217fa8f5b482f7293fae07b73ba6fe4ee8e745361e8cc70bc55cd0aaea670c15f31ffa58afefdf2afee001aecf2b83e",
            "697b73a17f17d631b57ae8cad7a7a721037d7e6e037558321ea8101dbcb5104b7b37e3d991e72a8a3522510f988e6653",
            "115b437404d70cfb44a2a1a150a21f413b7fed2db6c563532b4ddb22554f22793a5813992c940a57558a75b17c8e460d",
            "9d9b3bb2c35dbeca6e54da5e84da46c170744782c052f18e2582a85da0a625754f186a1495853adcad984e44358a5572",
            "65365b8c26830daa5b66a23527136cbf546cb8685cd0ba2e4d49c95501638dc14aa087d0516a6a6f657786962a1ca94b",
            "7de82cc1e99874bdcf8cafd838c87b28",
        ),
        m: "5e089ef2822f3a1739b26cf89231a3f444542d7c7d8e37a957d021db9ab22e79",
        k: "3e53a896b935033172eac7f85d6e44eb1452d6619c1dfbba2e623743b4a94bf0",
        hamk: "a8cbcda260add9d05d2aaf90e5e94736f58f77412375a52b104615063bf8b70b",
    },
    Vector {
        label: "short_A",
        name: "dave",
        password_hex: "7077",
        salt: "00070e151c232a31383f464d545b6269",
        a: "00006b727980878e959ca3aab1b8bfc6cdd4dbe2e9f0f7fe050c131a21282f36",
        b: "80878e959ca3aab1b8bfc6cdd4dbe2e9f0f7fe050c131a21282f363d444b5259",
        v: concat!(
            "664ad0b35798d739f8d5782f03a3bfddf5cc9fd68f6d523ee7ea7b2ff1721efeef02213a30fb84b3e692cbb69ea3c4c0",
            "f64db5754eb4cf2318e94b506241f26774040cb987d9824201da8e459483e50cafa1c0f7392eb489e3c019fcd10a506e",
            "6ffe0f7458cbba68ccb8dc53a73b5d14dc38a7f4a34c9ef1bcdb1818661dfa0fd0618fcd5338e275ec4ccf689c1ac100",
            "6c7f6b855e657745e504a1a33db3f47a858d9952bc9fdfde1b67aed9f383ed0d60bb3b65afd90afab4694fd49c48fc7a",
            "e338ce2c5e8897311453cd73ff91f7b23d2d6403cd9735aee62451e2d84cc630798a4239899d3b632df9126adc75d8f2",
            "1cecb288f58294155950bd1319601da0",
        ),
        big_a: concat!(
            "e45348fa7bfe642ad8e6ba282fc661d7e6ccdc0feaae1550602567ef0cfd336f5f962797432618e8fd3f37f90f0ff52f",
            "fad092bc97b1311ae81e6e66eb90b4708b9a106d52b97c40ff4e00165578033e7be732c06cea82fef572f76e50b55162",
            "2175b4189f59008fb47923f108e527f4efb2cf220484e4a2ed45c48d7539e158c0eb215cbb1a56489af9ef56dcfa52e9",
            "3346515bb2e9e65ff8c7ad62e9c5c191c18f158a05edb26cda114bc600bdc37a1d499d867b775f7d4937cd068e9984ec",
            "f522f29efecb690274430a65f70a1d598fce5563e55038780504b67cb8318d2aa5642491c6ce0f2f743a3e139e8749c7",
            "b57d8571aefa1c068c5460b0970e0d",
        ),
        big_b: concat!(
            "426b21d3f0257e7d047651f3a827df7a985b0a76082691df9aca99d2efd26dd8d4cfc3627eae39740d1fa2a3697d07ba",
            "f162d05e1410522b5701c505e5c3fb6b08afcbfc7ebf4b3314cd007d6252cae16ff06d800a8131f342e142c763cdd68f",
            "5b83b1db04cb2832f6640e9f04b7752799862db733b4088c971938c31ac80a287dfbba39e4b57671d5bf2780d1ed64bc",
            "2333e0e7555a18467a1379eb77de2038cba663a25e1fa9c1ec4b3c54197543ae66948dc3a7a622456ea417d442c7f0ec",
            "0051c1ceae2a1ad791f30adb5d268e9cc3764b270bbb75459861dce9250e37601747ab374c266db9d0bf1091b9967f1e",
            "85b789cc2231a8868ac3448eb49e0de6",
        ),
        m: "d3ec3a25cd6225f51b8a8552bb5abbb912ef5c3f849cbac76ae89aa0f2d5dfbe",
        k: "982145f77c262d2b0f9f002817deb7e51fdfb9760197479d6f03c71cf0fc160b",
        hamk: "6fba29ca9654aa2b277eaa8f441e73830bae5118e3d01acbd2d876571a605703",
    },
    Vector {
        label: "short_B",
        name: "erin",
        password_hex: "7077",
        salt: "00070e151c232a31383f464d545b6269",
        a: "11181f262d343b424950575e656c737a81888f969da4abb2b9c0c7ced5dce3ea",
        b: "00002930373e454c535a61686f767d848b9299a0a7aeb5bcc3cad1d8dfe6edf4",
        v: concat!(
            "3ebfd82bf677e5cb1f8f16c1f46451295a5e33e610e0228d05d08efe8bcb57a45c3cfebeeae8d2edb83b85f194e4fa44",
            "8d89226743ddee223a640d4ef5d58d38506897b237981b30580643a4e97c9f8d56d0b027e9f7ad3e84a7819d031a5fe4",
            "3de83000c31c75c3d5ba74f2e3d51f5c030b83c733b97f0cd18766c15837cc761dccc80fc433906b0888afc6bbd5b5e3",
            "4ea671df7ccd8a22aa856bab037f562dbd03e1a55347849a73e6a2606bd0cd97736c9af92aa1a6e9ca98e1280d5f17fb",
            "6dfcac5aab096f5829ba8f0f6bece97fe48b24b766499b000f666cc6eb404d2a1ff9a059eafe4861fe4c900739d00818",
            "7537ea6a23acc0d4930feacc5fe122ac",
        ),
        big_a: concat!(
            "0c94283d9e1505d506878e8a17b139c281a2b4ed8884f6183d94250d2ae68492bfa3677a8cf47d32d7b6254f4480935b",
            "68d17690c530a017b70639e08cfaad103141c5357b7521aadd2297c06e53916707aeb1212ec398abe4ff46e8df10dc04",
            "9ac0a29b2647f7d4f7f6a3fa266eb965b566d6c1e54e8dae9a5b233cf942bad7ba43f776a59cfc1388841ddaed0680f6",
            "f0751d6bcc04a228ee6605319db79e052a22390958fa00441cd462fd5abb54df9dbe22e9c3deca89c87116c51cd8b11a",
            "e28a4c08b3e49cb9b1ec677811891893401b8372f8bd53be774bb98953ebd4b6a153b0d55ffaed890957683b887cf0be",
            "93b2f87890f2f30a137825e4778257bd",
        ),
        big_b: concat!(
            "1135355effdc736fab9e69f77ffaf8c9832e02fd4edca8f156c5dd955dd4c92d8c4d884275aa1c166121e10727c7e3a1",
            "14b6b70e5250a7306006d18c0bfdf035d51fc51ec6c936c6d4c1cb3bbe0cb4204edabf8e963846e5139ff6a4b811c037",
            "73bc28619ed8af2eeeb039feba46d0b912f667c3eed4114f26f1e677f55fc909318edfcb2df5093dcf7d110525927fe1",
            "cd70d6ae8249033625dfced8f0564a06eae2a49085924a58ec20acac60f96167293b00ca98e463538db2749e2e9b5e21",
            "3d75956791f89ce298f39388255553e83bb0baee189f45a3078be39ef4be54931ab3cbf8201fa4ebdb34e48124272c26",
            "5a6123e2f669a17a4af0f884698043",
        ),
        m: "c2f47c6da6198f760755bdd9e25e2123696fbc7ae67f8feed89f81086a30dfe7",
        k: "0d717dc2e8cc95aca59febc42681532528b383095c7980e44a5017d321399710",
        hamk: "ff10c877921523774e43f39a99a14e6f91215d71ff8b60a7129823f495cd8378",
    },
];
