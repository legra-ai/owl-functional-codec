use tree_sitter::{Node, Parser};

/// The tree-sitter grammar of the owl-ms language server for Functional-Style
/// Syntax: a concrete syntax tree reader without an OWL model.
pub struct TreeSitter;

impl TreeSitter {
    /// Parse `text` and return the number of axioms in its syntax tree.
    pub fn axioms(text: &str) -> usize {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_owl_fn::LANGUAGE.into())
            .expect("owl-fn grammar loads");
        let tree = parser.parse(text, None).expect("tree-sitter parses");
        let root = tree.root_node();
        assert!(!root.has_error(), "tree-sitter-owl-fn reads the corpus");
        Self::count(root)
    }

    fn count(node: Node<'_>) -> usize {
        let mut cursor = node.walk();
        node.named_children(&mut cursor)
            .map(|child| {
                if child.kind() == "Axiom" {
                    1
                } else {
                    Self::count(child)
                }
            })
            .sum()
    }
}
