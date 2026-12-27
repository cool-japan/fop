//! Demonstration of border and background color property parsing
//!
//! This example shows how properties flow through the system:
//! XML → computed styles in the FO tree → TraitSet → Area → PDF rendering

use fop_core::FoTreeBuilder;
use fop_layout::LayoutEngine;
use fop_types::{Color, Length};
use std::io::Cursor;

fn main() {
    println!("=== Border and Background Color Property Parsing Demo ===\n");

    // XML with various border and background properties
    let xml = r###"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm">
            <fo:region-body margin="1in"/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block background-color="#FF0000" padding="5pt">
                Red background (hex color)
            </fo:block>
            <fo:block background-color="blue" padding="10pt">
                Blue background (named color)
            </fo:block>
            <fo:block border-top-width="2pt" border-top-color="green" border-top-style="solid">
                Green top border
            </fo:block>
            <fo:block border-width="2pt" border-color="red" border-style="solid">
                Red border all around
            </fo:block>
            <fo:block background-color="orange" padding="8pt">
                Orange background
            </fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"###;

    // Step 1: Parse FO tree
    println!("Step 1: Parsing FO tree from XML...");
    let cursor = Cursor::new(xml);
    let builder = FoTreeBuilder::new();
    let arena = builder.parse(cursor).expect("Failed to parse XML");
    println!("  ✓ Parsed {} nodes\n", arena.len());

    // Step 2: Examine properties in FO tree
    println!("Step 2: Examining properties in FO tree...");
    let mut bg_count = 0;
    let mut border_count = 0;

    for (id, node) in arena.iter() {
        // Text has the style of the element that it is in.
        if node.data.element_name() == "#text" {
            continue;
        }
        let color = node.style.background.color;
        if color != Color::TRANSPARENT {
            println!("  {}: background-color = {}", id, color);
            bg_count += 1;
        }
        let width = node.style.border.sides.before.width.length.length;
        if width != Length::ZERO {
            println!("  {}: border-before-width = {}", id, width);
            border_count += 1;
        }
    }
    println!(
        "  ✓ Found {} background colors, {} borders\n",
        bg_count, border_count
    );

    // Step 3: Create layout (extracts properties to TraitSet)
    println!("Step 3: Creating layout (extracting properties to TraitSet)...");
    let engine = LayoutEngine::new();

    let area_tree = engine.layout(&arena).expect("Failed to layout");
    println!("  ✓ Created area tree with {} areas\n", area_tree.len());

    // Step 4: Verify TraitSet in areas
    println!("Step 4: Verifying TraitSet in areas...");
    let mut trait_bg_count = 0;
    let mut trait_border_count = 0;

    for (id, node) in area_tree.iter() {
        if let Some(bg_color) = node.area.traits.background_color {
            println!("  Area {:?}: background_color = {}", id, bg_color);
            trait_bg_count += 1;
        }

        if let Some(border_widths) = node.area.traits.border_width {
            if border_widths[0] != Length::ZERO
                || border_widths[1] != Length::ZERO
                || border_widths[2] != Length::ZERO
                || border_widths[3] != Length::ZERO
            {
                println!(
                    "  Area {:?}: border_width = [{}, {}, {}, {}]",
                    id, border_widths[0], border_widths[1], border_widths[2], border_widths[3]
                );
                trait_border_count += 1;
            }
        }
    }
    println!(
        "  ✓ Found {} background colors, {} borders in TraitSet\n",
        trait_bg_count, trait_border_count
    );

    // Summary
    println!("=== Summary ===");
    println!("✓ Step 1: XML parsed to FO tree");
    println!("✓ Step 2: Styles computed");
    println!("✓ Step 3: Layout created, properties extracted");
    println!("✓ Step 4: TraitSet populated with border/background properties");
    println!("\nProperty flow complete!");
    println!("  FO tree with computed styles → TraitSet → Area → (ready for PDF rendering)");

    // Test shorthand expansion
    println!("\n=== Testing Shorthand Expansion ===");
    let shorthand_xml = r###"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block border-width="2pt" border-color="red" border-style="solid">Test</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"###;

    let cursor2 = Cursor::new(shorthand_xml);
    let builder2 = FoTreeBuilder::new();
    let arena2 = builder2.parse(cursor2).expect("Failed to parse");

    for (_id, node) in arena2.iter() {
        if node.data.element_name() != "block" {
            continue;
        }
        let sides = node.style.border.sides;
        println!("Border shorthand expanded to:");
        for side in sides.physical(node.style.language.writing_mode) {
            println!("  {} {}", side.width.length.length, side.color);
            assert_eq!(side.width.length.length, Length::from_pt(2.0));
            assert_eq!(side.color, Color::RED);
        }
    }

    println!("\n=== Done ===");
}
