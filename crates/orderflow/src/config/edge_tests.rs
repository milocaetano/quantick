use super::*;

fn colors(flat_rims: Option<[u8; 2]>) -> BubbleColors<u8> {
    BubbleColors {
        buy: 1,
        sell: 2,
        front: 0,
        trail: 0,
        text: 0,
        crown_backing: 0,
        separator: 0,
        crown_buy: 0,
        crown_sell: 0,
        flat_rims,
    }
}

/// A rimmed palette edges each side in its own rim inside the wider lit
/// halo; any other keeps the separator hair and no rim.
#[test]
fn a_rimmed_palette_edges_flat_and_any_other_keeps_the_hair() {
    let rimmed = colors(Some([10, 20]));
    let buy = rimmed.edge(Side::Buy, 12.0);
    assert_eq!(buy.flat_rim, Some(10));
    assert_eq!(buy.separator, lit_halo_width(12.0));
    assert_eq!(rimmed.edge(Side::Sell, 12.0).flat_rim, Some(20));
    let plain = colors(None).edge(Side::Buy, 12.0);
    assert_eq!(plain.flat_rim, None);
    assert_eq!(plain.separator, separator_ring_width(12.0));
    let hair = separator_ring_width(12.0);
    let rings: Vec<_> = plain.rings(12.0, 7).collect();
    assert_eq!(rings, [(12.0 + hair / 2.0, hair, 7, 1.0)]);
    let lit: Vec<_> = buy.rings(12.0, 7).collect();
    let halo = lit_halo_width(12.0);
    let rim = (12.0, FLAT_RIM_PX, 10, RIM_ALPHA);
    assert_eq!(lit, [(12.0 + halo / 2.0, halo, 7, 1.0), rim]);
}
