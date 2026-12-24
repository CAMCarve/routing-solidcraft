//! The starter records' ids: GUIDs, each drawn once at random and fixed here, so a starter record
//! has the same id wherever it is made, in SolidCraft or in the CAMCarve Vault. A record anyone
//! adds gets a new random GUID, never an id made from its name. They are written as SolidCraft's
//! object ids are: 26 characters of lowercase Crockford base32 holding a version 4 UUID.

/// The starter machines.
pub mod machine {
    pub const GENERIC_GRBL_ROUTER: &str = "57b7a4wnzj80rss4xxrk7c4s19";
    pub const XTOOL_D1_PRO: &str = "6yp09s4t5s8ecsswh3y8s2cfm6";
}

/// The starter materials.
pub mod material {
    pub const SOFTWOOD: &str = "2anxve8vy19mdabdsn165kgjme";
    pub const HARDWOOD: &str = "7wte2gn5jm8mnrw3jps0ctjs7t";
    pub const SOFTWOOD_PLYWOOD: &str = "5hhw90zp9e8w887g3xk25fkfb0";
    pub const BALTIC_BIRCH_PLYWOOD: &str = "72zh4y65zf9tdsb73076csde1j";
    pub const MDF: &str = "7sgd2sw88q9herhx1wytm9knmr";
    pub const PARTICLEBOARD: &str = "5vvccv7jsc8sqa7zmy8zpynan4";
    pub const CAST_ACRYLIC: &str = "6txm7hzb5x8k4stysxm5z3re2q";
    pub const EXTRUDED_ACRYLIC: &str = "34tz4053ex9qe8mrjqysfw930e";
    pub const HDPE: &str = "5djb8awrxg9arb30tkmfprhv6h";
    pub const POLYCARBONATE: &str = "1w0n4fz146923rpa7jkfp46tns";
    pub const PVC_FOAM_BOARD: &str = "5hk5g1qzvn9jn81zzcs7tw0w7v";
    pub const ABS: &str = "56nzszmznj9sz9hg3zrg9xfrts";
    pub const ALUMINIUM: &str = "2vhgjqpcp28my98ahzrsfw3pxe";
    pub const BRASS: &str = "4tbj00fp169ejts419rwvywq6z";
    pub const SOLID_SURFACE: &str = "091kc2wwhh9hgv1rwyg909q9vx";
    pub const HDU_FOAM: &str = "4aaav9e2e79pp9f5taqwqdhrmr";
    pub const XPS_FOAM: &str = "0ggakg2n4c9svbspfht9b34jh6";
    pub const G10_FR4: &str = "3081qpm7c099wvph1namyzwe2h";
    pub const CARBON_FIBRE: &str = "25gjy4v6s58b49z7t2bbrxbxzm";
}

/// The starter library's tools.
pub mod tool {
    pub const END_MILL_1_8_IN: &str = "02mfze8pp78r9vtv6t60z6140c";
    pub const END_MILL_1_4_IN: &str = "4dn94vg155828tkfvwe2zaf6m7";
    pub const END_MILL_6_MM: &str = "14dryhdhx98rarbg7tnwys9emj";
    pub const BALL_NOSE_1_8_IN: &str = "2n6knc0p848xzae22wdabsfkz0";
    pub const BALL_NOSE_1_4_IN: &str = "4b31px98139k9ry7jfp4ayaa2q";
    pub const BULL_NOSE_1_4_IN_R1: &str = "1w7vpjyanp86cbkchg7bewb53h";
    pub const TAPERED_BALL_NOSE_1_16_IN: &str = "2a4fehr0sb835t2pj7z1khnr8s";
    pub const V_BIT_60_DEG: &str = "5zyvqrjwph9n9aaphtyk7zq0r8";
    pub const V_BIT_90_DEG: &str = "2p8exrsvd891db7d4bh6h4hqr4";
    pub const ENGRAVER_30_DEG_0_2_MM: &str = "6mqr7pj0q39rqr17jkc2bxxct8";
    pub const DRILL_3_MM: &str = "71gzx7fzhv9278ngaz2f34szmk";
    pub const DRILL_6_MM: &str = "1f4c4chc3583brt45hm1krcf1q";
    pub const THREAD_MILL_4_MM: &str = "1nkp3hgb788hnstmmtxgv34gme";
    pub const KEYHOLE_3_8_IN: &str = "7cgyahwyvt8y7rfafkrvhz75sh";
    pub const DRAG_KNIFE_0_25_MM: &str = "513y970bk99fat4dr5bc90s84v";
    pub const XTOOL_D1_PRO_10_W_LASER: &str = "1jka0a5raw84gtc11x0qbfmnb9";
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const DIGITS: &str = "0123456789abcdefghjkmnpqrstvwxyz";

    /// `id` as an object id spells a version 4 UUID: 26 base32 digits (the first `0` to `7`), the
    /// version digit 4 and the variant bits `10`.
    fn is_guid(id: &str) -> bool {
        let Some(bits) = (id.len() == 26).then(|| id.chars().try_fold(0u128, |n, c| Some(n.checked_mul(32)? + DIGITS.find(c)? as u128))).flatten()
        else {
            return false;
        };
        (bits >> 76) & 0xf == 4 && (bits >> 62) & 0x3 == 2
    }

    /// Every starter id is a version 4 GUID in the object-id spelling, and no two are alike.
    #[test]
    fn starter_ids_are_distinct_version_4_guids() {
        let all = [
            machine::GENERIC_GRBL_ROUTER,
            machine::XTOOL_D1_PRO,
            material::SOFTWOOD,
            material::HARDWOOD,
            material::SOFTWOOD_PLYWOOD,
            material::BALTIC_BIRCH_PLYWOOD,
            material::MDF,
            material::PARTICLEBOARD,
            material::CAST_ACRYLIC,
            material::EXTRUDED_ACRYLIC,
            material::HDPE,
            material::POLYCARBONATE,
            material::PVC_FOAM_BOARD,
            material::ABS,
            material::ALUMINIUM,
            material::BRASS,
            material::SOLID_SURFACE,
            material::HDU_FOAM,
            material::XPS_FOAM,
            material::G10_FR4,
            material::CARBON_FIBRE,
            tool::END_MILL_1_8_IN,
            tool::END_MILL_1_4_IN,
            tool::END_MILL_6_MM,
            tool::BALL_NOSE_1_8_IN,
            tool::BALL_NOSE_1_4_IN,
            tool::BULL_NOSE_1_4_IN_R1,
            tool::TAPERED_BALL_NOSE_1_16_IN,
            tool::V_BIT_60_DEG,
            tool::V_BIT_90_DEG,
            tool::ENGRAVER_30_DEG_0_2_MM,
            tool::DRILL_3_MM,
            tool::DRILL_6_MM,
            tool::THREAD_MILL_4_MM,
            tool::KEYHOLE_3_8_IN,
            tool::DRAG_KNIFE_0_25_MM,
            tool::XTOOL_D1_PRO_10_W_LASER,
        ];
        let distinct: std::collections::BTreeSet<_> = all.iter().collect();
        assert_eq!(distinct.len(), all.len());
        for id in all {
            assert!(is_guid(id), "{id}");
        }
    }
}
