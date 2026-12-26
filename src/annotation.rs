use owl_structural_model::{
    Annotation, AnnotationSubject, AnnotationValue, Axiom, AxiomAnnotations, Individual,
};
use tokio::io::AsyncRead;

use super::{FunctionalReader, ReadError, Token};

impl<R: AsyncRead + Unpin + Send> FunctionalReader<R> {
    pub(super) async fn axiom_annotations(&mut self) -> Result<AxiomAnnotations, ReadError> {
        let mut nodes = 0;
        let mut annotations = Vec::new();
        loop {
            let token = self.required("axiom annotation or operand").await?;
            if !is_annotation(&token) {
                self.lookahead = Some(token);
                return Ok(AxiomAnnotations::new(annotations));
            }
            // Boxed: annotations are uncommon, and inlining their future would
            // enlarge every axiom's.
            annotations.push(Box::pin(self.annotation(&mut nodes)).await?);
        }
    }

    pub(super) async fn annotation(&mut self, nodes: &mut usize) -> Result<Annotation, ReadError> {
        self.reserve_annotation(nodes)?;
        self.expect(Token::Open, "opening annotation parenthesis")
            .await?;
        let mut frames = vec![Vec::new()];
        loop {
            let token = self
                .required("nested annotation or annotation property")
                .await?;
            if is_annotation(&token) {
                if frames.len() == self.structure.annotation_depth {
                    return Err(ReadError::AnnotationLimit {
                        limit: self.structure.annotation_depth,
                        dimension: "nesting levels",
                    });
                }
                self.reserve_annotation(nodes)?;
                self.expect(Token::Open, "opening annotation parenthesis")
                    .await?;
                frames.push(Vec::new());
                continue;
            }
            let property = self.expand(token)?;
            let value = self.annotation_value().await?;
            self.expect(Token::Close, "closing annotation parenthesis")
                .await?;
            let children = frames.pop().expect("annotation has a frame");
            let annotation =
                Annotation::new(property, value).with_annotations(AxiomAnnotations::new(children));
            let Some(parent) = frames.last_mut() else {
                return Ok(annotation);
            };
            parent.push(annotation);
        }
    }

    fn reserve_annotation(&self, nodes: &mut usize) -> Result<(), ReadError> {
        let limit = self.structure.annotation_nodes;
        if *nodes == limit {
            return Err(ReadError::AnnotationLimit {
                limit,
                dimension: "nodes",
            });
        }
        *nodes += 1;
        Ok(())
    }

    pub(super) async fn annotation_assertion(&mut self) -> Result<Axiom, ReadError> {
        let property = self.required_iri().await?;
        let subject = match self.individual().await? {
            Individual::Named(iri) => AnnotationSubject::Iri(iri),
            Individual::Anonymous(blank) => AnnotationSubject::AnonymousIndividual(blank),
        };
        let value = self.annotation_value().await?;
        Ok(Axiom::annotation_assertion(property, subject, value))
    }

    async fn annotation_value(&mut self) -> Result<AnnotationValue, ReadError> {
        let token = self.required("annotation value").await?;
        if matches!(token, Token::Quoted(_)) {
            return self.literal(token).await.map(AnnotationValue::Literal);
        }
        if matches!(&token, Token::Word(word) if word.starts_with("_:")) {
            let Individual::Anonymous(blank) = self.expand_individual(token)? else {
                return Err(ReadError::Syntax("anonymous annotation value"));
            };
            return Ok(AnnotationValue::AnonymousIndividual(blank));
        }
        self.expand(token).map(AnnotationValue::Iri)
    }
}

fn is_annotation(token: &Token) -> bool {
    matches!(token, Token::Word(word) if word == "Annotation")
}
