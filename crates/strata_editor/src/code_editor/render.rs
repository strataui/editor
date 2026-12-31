//! Blueprint DOM rendering, syntax token classes, and virtualized viewport rendering.

use super::CodeEditor;
use crate::language::{SyntaxToken, TokenType};
use strata_dom::{NodeBlueprint, Tag};

impl CodeEditor {
    /// Renders a complete code editor view blueprint with default styling.
    pub fn render(&self) -> NodeBlueprint {
        self.render_blueprint("")
    }

    /// Renders a complete code editor view blueprint with line numbering gutter and syntax tokens.
    pub fn render_blueprint(&self, class_style: &str) -> NodeBlueprint {
        if self.buffer.line_count() > 100 {
            return self.render_virtualized(0.0, 800.0, 24.0, class_style);
        }

        let mut row_nodes = Vec::new();

        let visible_lines = self.buffer.slice_lines(0, self.buffer.line_count());
        let active_line = self.cursors.primary().focus.line;

        for (l_idx, line_str) in visible_lines {
            let is_active = l_idx == active_line;

            let row_class = if is_active {
                "flex items-center font-mono text-sm leading-6 bg-slate-800/40 hover:bg-slate-800/60"
            } else {
                "flex items-center font-mono text-sm leading-6 hover:bg-slate-800/30"
            };

            let visual_sublines = if let Some(cols) = self.wrap_column {
                crate::soft_wrap::wrap_logical_line(line_str, l_idx, cols, true)
            } else {
                vec![crate::soft_wrap::VisualLine {
                    logical_line: l_idx,
                    visual_subline: 0,
                    text: line_str.to_string(),
                    char_start: 0,
                    char_end: line_str.chars().count(),
                    is_continuation: false,
                }]
            };

            for vline in visual_sublines {
                let gutter_text = if vline.is_continuation {
                    "↳".to_string()
                } else {
                    (l_idx + 1).to_string()
                };

                let gutter_node = NodeBlueprint::element(
                    Tag::Span,
                    vec![
                        "w-12 text-right pr-4 select-none text-slate-500 font-mono text-xs"
                            .to_string(),
                    ],
                    Vec::new(),
                    vec![NodeBlueprint::text(gutter_text)],
                );

                let tokens = self.tokenize_line(l_idx, &vline.text);
                let line_token_nodes = Self::build_token_nodes(&vline.text, tokens);

                let code_node = NodeBlueprint::element(
                    Tag::Span,
                    vec!["flex-1 pl-2 whitespace-pre".to_string()],
                    Vec::new(),
                    line_token_nodes,
                );

                row_nodes.push(NodeBlueprint::element(
                    Tag::Div,
                    vec![row_class.to_string()],
                    Vec::new(),
                    vec![gutter_node, code_node],
                ));
            }
        }

        let container_class = format!(
            "bg-slate-950 text-slate-200 border border-slate-800 rounded-lg p-4 font-mono overflow-x-auto {}",
            class_style
        );

        NodeBlueprint::element(Tag::Div, vec![container_class], Vec::new(), row_nodes)
    }

    /// Maps a semantic [`TokenType`] to a Tailwind utility class string.
    pub fn token_type_class(token_type: TokenType) -> &'static str {
        match token_type {
            TokenType::Keyword => "text-purple-400 font-semibold",
            TokenType::ControlFlow => "text-fuchsia-400 font-semibold",
            TokenType::Type => "text-amber-400 font-medium",
            TokenType::Function => "text-blue-400",
            TokenType::Macro => "text-indigo-300 font-medium",
            TokenType::Identifier => "text-slate-200",
            TokenType::Parameter => "text-orange-200",
            TokenType::Property => "text-sky-300",
            TokenType::String => "text-emerald-400",
            TokenType::StringEscape => "text-teal-300 font-semibold",
            TokenType::Number => "text-orange-400",
            TokenType::Boolean => "text-amber-300 font-semibold",
            TokenType::Comment => "text-slate-500 italic",
            TokenType::DocComment => "text-slate-400 italic",
            TokenType::Operator => "text-rose-400",
            TokenType::Punctuation => "text-slate-400",
            TokenType::Tag => "text-cyan-400",
            TokenType::Attribute => "text-sky-300",
            TokenType::Namespace => "text-amber-200",
            TokenType::Heading => "text-cyan-300 font-bold",
            TokenType::Link => "text-blue-300 underline",
            TokenType::Variable => "text-violet-300",
        }
    }

    fn build_token_nodes(line_text: &str, tokens: Vec<SyntaxToken>) -> Vec<NodeBlueprint> {
        let mut line_token_nodes = Vec::new();
        if tokens.is_empty() {
            line_token_nodes.push(NodeBlueprint::text(line_text));
            return line_token_nodes;
        }

        let mut last_col = 0usize;
        for token in tokens {
            let start_col = token.start_col.min(line_text.len());
            let end_col = token.end_col.min(line_text.len());
            if start_col > last_col
                && line_text.is_char_boundary(last_col)
                && line_text.is_char_boundary(start_col)
            {
                line_token_nodes.push(NodeBlueprint::text(&line_text[last_col..start_col]));
            }

            let color_class = Self::token_type_class(token.token_type);
            line_token_nodes.push(NodeBlueprint::element(
                Tag::Span,
                vec![color_class.to_string()],
                Vec::new(),
                vec![NodeBlueprint::text(token.text)],
            ));
            last_col = end_col.max(last_col);
        }
        if last_col < line_text.len() && line_text.is_char_boundary(last_col) {
            line_token_nodes.push(NodeBlueprint::text(&line_text[last_col..]));
        }
        line_token_nodes
    }

    /// Renders a virtualized viewport slice of the code editor.
    ///
    /// Only the lines currently visible in the scroll viewport (plus an overscan margin)
    /// are laid out and styled into DOM blueprint nodes. Spacer containers at the top
    /// and bottom maintain the exact natural scroll height of the entire document.
    pub fn render_virtualized(
        &self,
        scroll_top: f32,
        viewport_height: f32,
        line_height: f32,
        class_style: &str,
    ) -> NodeBlueprint {
        let total_lines = self.buffer.line_count();
        let effective_lh = line_height.max(1.0);

        let first_visible = (scroll_top / effective_lh).floor() as usize;
        let visible_count = (viewport_height / effective_lh).ceil() as usize;

        // Apply a 2-line overscan buffer for smooth scrolling
        let start_line = first_visible.saturating_sub(2).min(total_lines);
        let end_line = (first_visible + visible_count + 2).min(total_lines);

        let top_spacer_height = start_line as f32 * effective_lh;
        let bottom_spacer_height = (total_lines.saturating_sub(end_line)) as f32 * effective_lh;

        let mut row_nodes = Vec::new();

        // Top spacer for virtual scroll height preservation
        if top_spacer_height > 0.0 {
            row_nodes.push(NodeBlueprint::element(
                Tag::Div,
                vec![format!(
                    "h-[{:.1}px] w-full pointer-events-none",
                    top_spacer_height
                )],
                Vec::new(),
                Vec::new(),
            ));
        }

        let visible_lines = self
            .buffer
            .slice_lines(start_line, end_line.saturating_sub(start_line));
        let active_line = self.cursors.primary().focus.line;

        for (l_idx, line_str) in visible_lines {
            let is_active = l_idx == active_line;

            let row_class = if is_active {
                "flex items-center font-mono text-sm leading-6 bg-slate-800/40 hover:bg-slate-800/60"
            } else {
                "flex items-center font-mono text-sm leading-6 hover:bg-slate-800/30"
            };

            let visual_sublines = if let Some(cols) = self.wrap_column {
                crate::soft_wrap::wrap_logical_line(line_str, l_idx, cols, true)
            } else {
                vec![crate::soft_wrap::VisualLine {
                    logical_line: l_idx,
                    visual_subline: 0,
                    text: line_str.to_string(),
                    char_start: 0,
                    char_end: line_str.chars().count(),
                    is_continuation: false,
                }]
            };

            for vline in visual_sublines {
                let gutter_text = if vline.is_continuation {
                    "↳".to_string()
                } else {
                    (l_idx + 1).to_string()
                };

                let gutter_class = if vline.is_continuation {
                    "w-12 text-right pr-4 select-none text-slate-600 font-mono text-xs"
                } else {
                    "w-12 text-right pr-4 select-none text-slate-500 font-mono text-xs"
                };

                let gutter_node = NodeBlueprint::element(
                    Tag::Span,
                    vec![gutter_class.to_string()],
                    Vec::new(),
                    vec![NodeBlueprint::text(gutter_text)],
                );

                // Tokens
                let tokens = self.tokenize_line(l_idx, &vline.text);
                let line_token_nodes = Self::build_token_nodes(&vline.text, tokens);

                let code_node = NodeBlueprint::element(
                    Tag::Span,
                    vec!["flex-1 pl-2 whitespace-pre".to_string()],
                    Vec::new(),
                    line_token_nodes,
                );

                row_nodes.push(NodeBlueprint::element(
                    Tag::Div,
                    vec![row_class.to_string()],
                    Vec::new(),
                    vec![gutter_node, code_node],
                ));
            }
        }

        // Bottom spacer for virtual scroll height preservation
        if bottom_spacer_height > 0.0 {
            row_nodes.push(NodeBlueprint::element(
                Tag::Div,
                vec![format!(
                    "h-[{:.1}px] w-full pointer-events-none",
                    bottom_spacer_height
                )],
                Vec::new(),
                Vec::new(),
            ));
        }

        let container_class = format!(
            "bg-slate-950 text-slate-200 border border-slate-800 rounded-lg p-4 font-mono overflow-y-auto {}",
            class_style
        );

        NodeBlueprint::element(Tag::Div, vec![container_class], Vec::new(), row_nodes)
    }
}
