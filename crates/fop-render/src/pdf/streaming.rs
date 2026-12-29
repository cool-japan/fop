//! Streaming PDF renderer for incremental document generation
//!
//! This module provides a streaming PDF renderer that can build PDF documents
//! incrementally, adding pages one at a time without keeping all pages in memory.

use super::document::{PdfDocument, PdfPage};
use super::image::{ImageCollection, ImageUse};
use super::writer::{PagePainter, TextFonts};
use crate::engine::Conversion;
use fop_layout::{AreaId, AreaTree, AreaType};
use fop_types::Result;
use std::collections::HashMap;
use std::io::Write;

/// Streaming PDF renderer that builds documents incrementally
///
/// Unlike the standard PdfRenderer which requires the full area tree,
/// this renderer accepts pages one at a time and can generate PDF output
/// incrementally to minimize memory usage.
pub struct StreamingPdfRenderer {
    /// The fonts of the texts, and where problems go
    conversion: Conversion,

    /// The PDF document being built
    document: PdfDocument,

    /// The images of all pages so far
    images: ImageCollection,

    /// Map from area IDs to images (within current page)
    image_map: HashMap<AreaId, ImageUse>,

    /// Map from area IDs to graphics states with an opacity (current page)
    opacity_map: HashMap<AreaId, usize>,

    /// The fonts of all texts so far
    fonts: TextFonts,

    /// Total number of pages added
    page_count: usize,
}

impl StreamingPdfRenderer {
    /// Create a new streaming PDF renderer for text in the standard 14 fonts
    ///
    /// Problems with fonts and images go to the log.
    pub fn new() -> Self {
        Self::for_conversion(&Conversion::standard())
    }

    /// Create a streaming PDF renderer for pages that are laid out with the
    /// [`services`](Conversion::services) of this conversion
    pub fn for_conversion(conversion: &Conversion) -> Self {
        let mut document = PdfDocument::new();
        document.info.title = Some("FOP Streaming PDF".to_string());

        Self {
            conversion: conversion.clone(),
            document,
            images: ImageCollection::new(conversion.context().clone()),
            image_map: HashMap::new(),
            opacity_map: HashMap::new(),
            fonts: TextFonts::default(),
            page_count: 0,
        }
    }

    /// Add a single page from an area tree to the PDF
    ///
    /// This method processes one page at a time. After this call returns,
    /// the area_tree can be dropped to free memory.
    ///
    /// # Arguments
    ///
    /// * `area_tree` - Area tree containing exactly one page
    ///
    /// # Returns
    ///
    /// Returns Ok(()) if the page was successfully added, or an error otherwise.
    pub fn add_page(&mut self, area_tree: &AreaTree) -> Result<()> {
        // First pass: collect all images and add them to the document
        self.image_map = self.images.collect(area_tree, &mut self.document)?;
        self.collect_opacities(area_tree);
        self.fonts
            .collect(&self.conversion, area_tree, &mut self.document)?;

        // Second pass: find the page area and render it
        for (id, node) in area_tree.iter() {
            if matches!(node.area.area_type, AreaType::Page) {
                let page = self.render_page(area_tree, id)?;
                self.document.add_page(page);
                self.page_count += 1;
                return Ok(());
            }
        }

        Err(fop_types::FopError::Generic(
            "No page area found in area tree".to_string(),
        ))
    }

    /// Write the PDF to an output stream
    ///
    /// This finalizes the PDF document and writes all data to the output stream.
    /// After this call, no more pages can be added.
    pub fn write_to<W: Write>(self, writer: &mut W) -> Result<()> {
        let bytes = self.document.to_bytes()?;
        writer
            .write_all(&bytes)
            .map_err(|e| fop_types::FopError::Generic(format!("Failed to write PDF: {}", e)))?;
        Ok(())
    }

    /// Get the bytes of the PDF document
    ///
    /// This finalizes the PDF document and returns all bytes.
    /// After this call, no more pages can be added.
    pub fn to_bytes(self) -> Result<Vec<u8>> {
        self.document.to_bytes()
    }

    /// Get the number of pages added so far
    pub fn page_count(&self) -> usize {
        self.page_count
    }

    /// Set the PDF document title
    pub fn set_title(&mut self, title: String) {
        self.document.info.title = Some(title);
    }

    /// Set the PDF document author
    pub fn set_author(&mut self, author: String) {
        self.document.info.author = Some(author);
    }

    /// Set the PDF document subject
    pub fn set_subject(&mut self, subject: String) {
        self.document.info.subject = Some(subject);
    }

    /// Add a graphics state for every area that is not opaque
    fn collect_opacities(&mut self, area_tree: &AreaTree) {
        self.opacity_map.clear();
        for (id, node) in area_tree.iter() {
            if let Some(opacity) = node.area.traits.opacity {
                if (opacity - 1.0).abs() > f64::EPSILON {
                    let state = self.document.add_ext_g_state(opacity, opacity);
                    self.opacity_map.insert(id, state);
                }
            }
        }
    }

    /// Render a single page from the area tree
    fn render_page(&self, area_tree: &AreaTree, page_id: AreaId) -> Result<PdfPage> {
        PagePainter {
            area_tree,
            images: &self.image_map,
            opacities: &self.opacity_map,
            fonts: &self.fonts,
        }
        .page(page_id)
    }
}

impl Default for StreamingPdfRenderer {
    fn default() -> Self {
        Self::new()
    }
}
