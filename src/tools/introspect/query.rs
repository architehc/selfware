//! Semantic Code Query Engine with BM25 Ranking
//!
//! Provides search across codebase using BM25 ranking, with token-aware
//! result packing for limited context windows.

use anyhow::Result;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::budget::TokenBudget;
use super::parser::{parse, Language, ParsedFile, Symbol};
use crate::token_count::estimate_content_tokens;

/// BM25 ranking parameters
const BM25_K1: f64 = 1.2;
const BM25_B: f64 = 0.75;

/// Code query engine with BM25 indexing
pub struct CodeQueryEngine {
    /// Document frequency: term -> number of documents containing it
    doc_freq: HashMap<String, usize>,
    /// Total number of documents
    total_docs: usize,
    /// Average document length (in tokens)
    avg_doc_len: f64,
    /// Walked corpus files must be read from the checked discovery descriptor.
    /// Exact user-named files leave this false.
    discovered: bool,
}

/// Discovered corpus bytes stay on the descriptor checked for `nlink == 1`.
/// A later `read_to_string` of the pathname can follow a swapped hard link.
fn read_discovered_source(path: &Path) -> Option<String> {
    if crate::safety::source_context::path_contains_private_discovery_state(path) {
        return None;
    }
    let file = crate::safety::source_context::open_broad_discovery_regular(path).ok()?;
    crate::tools::file::read_handle_to_string_capped(file, crate::tools::file::MAX_SOURCE_READ_SIZE)
        .ok()
}

pub(super) async fn read_query_source(path: &Path, discovered: bool) -> Option<String> {
    if !discovered {
        return crate::tools::file::read_to_string_capped_async(
            path,
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )
        .await
        .ok();
    }
    let path = path.to_path_buf();
    crate::tools::workspace_root::spawn_blocking(move || read_discovered_source(&path))
        .await
        .ok()
        .flatten()
}

/// A ranked search result
#[derive(Debug, Clone)]
pub struct RankedResult {
    pub path: PathBuf,
    pub relevance: f64,
    pub matched_symbols: Vec<Symbol>,
}

/// Query results with token budget awareness
#[derive(Debug, Clone)]
pub struct QueryResults {
    /// Matching files packed into the budget, most relevant first.
    pub results: Vec<RankedResult>,
    pub tokens_used: usize,
    /// Files with at least one matching symbol, packed or not.
    pub total_matches: usize,
    /// Files that could not be read (e.g. > 10 MiB or unreadable).
    pub files_unreadable: usize,
    /// Matching files omitted because `TokenBudget` was exhausted.
    pub budget_dropped_files: usize,
}

impl CodeQueryEngine {
    /// Create a new query engine
    pub fn new() -> Self {
        Self {
            doc_freq: HashMap::new(),
            total_docs: 0,
            avg_doc_len: 0.0,
            discovered: false,
        }
    }

    /// `discovered` selects the walk read. An exact user-named file stays false.
    pub(super) fn set_discovered_sources(&mut self, discovered: bool) {
        self.discovered = discovered;
    }

    /// Rank files by relevance to query.
    ///
    /// The score is recomputed here: BM25 of the query terms against each
    /// file's parsed symbols and module docs, multiplied by the caller's
    /// `base_score` (pass 1.0 for none). The query therefore decides the
    /// order even when every base score is equal. Call
    /// [`build_index`](Self::build_index) over the same files first, or IDF
    /// is flat and length normalisation divides by an average of 1.
    pub async fn rank_files(&self, files: &[(PathBuf, f64)], query: &str) -> Vec<(PathBuf, f64)> {
        let query_terms = tokenize(query);
        let mut ranked = Vec::new();

        for (path, base_score) in files {
            // Read and parse file
            if let Some(content) = read_query_source(path, self.discovered).await {
                let language = Language::detect(path, None);
                let parsed = parse(&content, language);

                // Calculate BM25 score using measured token length (AGENTS.md Rule 4)
                let doc_tokens = estimate_content_tokens(&content);
                let score = self.bm25_score(&parsed, &query_terms, doc_tokens);
                let combined_score = score * base_score;

                ranked.push((path.clone(), combined_score));
            } else {
                // If can't read, use base score
                ranked.push((path.clone(), *base_score));
            }
        }

        // Sort by relevance descending
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        ranked
    }

    /// Execute a query with token budget.
    ///
    /// Every file is scored first; matches are then packed into the budget
    /// in RELEVANCE order (highest BM25 first), all or nothing per file. The
    /// old loop packed in directory-listing order and never sorted, so the
    /// computed relevance was discarded and `max_results` kept the first
    /// files listed, not the best ones; `total_matches` counted only the
    /// packed results, so it could never exceed them (2026-09 introspect
    /// review sweep).
    pub async fn search(
        &self,
        query: &str,
        files: &[PathBuf],
        budget: &TokenBudget,
    ) -> Result<QueryResults> {
        let query_terms = tokenize(query);
        let mut matches: Vec<(RankedResult, usize)> = Vec::new();
        let mut files_unreadable = 0usize;

        for path in files {
            if let Some(content) = read_query_source(path, self.discovered).await {
                let language = Language::detect(path, None);
                let parsed = parse(&content, language);

                // Calculate relevance score before consuming symbols (AGENTS.md Rule 4)
                let doc_tokens = estimate_content_tokens(&content);
                let score = self.bm25_score(&parsed, &query_terms, doc_tokens);

                // Find matching symbols
                let matched: Vec<Symbol> = parsed
                    .symbols
                    .into_iter()
                    .filter(|s| self.symbol_matches(s, &query_terms))
                    .collect();

                if !matched.is_empty() {
                    let symbol_tokens: usize = matched
                        .iter()
                        .map(|s| estimate_content_tokens(&s.render()))
                        .sum();
                    matches.push((
                        RankedResult {
                            path: path.clone(),
                            relevance: score,
                            matched_symbols: matched,
                        },
                        symbol_tokens,
                    ));
                }
            } else {
                files_unreadable = files_unreadable.saturating_add(1);
            }
        }

        let total_matches = matches.len();
        // Stable sort: equal scores keep the input order.
        matches.sort_by(|a, b| {
            b.0.relevance
                .partial_cmp(&a.0.relevance)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let mut results = Vec::new();
        let mut tokens_used = 0;
        let mut budget_dropped_files = 0usize;
        for (result, symbol_tokens) in matches {
            if tokens_used + symbol_tokens <= budget.remaining() {
                results.push(result);
                tokens_used += symbol_tokens;
            } else {
                budget_dropped_files = budget_dropped_files.saturating_add(1);
            }
        }

        Ok(QueryResults {
            results,
            tokens_used,
            total_matches,
            files_unreadable,
            budget_dropped_files,
        })
    }

    /// Calculate BM25 score for a document
    fn bm25_score(&self, parsed: &ParsedFile, query_terms: &[String], doc_len: usize) -> f64 {
        let mut score = 0.0;
        let doc_len_norm = doc_len as f64 / self.avg_doc_len.max(1.0);

        for term in query_terms {
            let tf = self.term_frequency(parsed, term);
            let idf = self.idf(term);

            let numerator = tf * (BM25_K1 + 1.0);
            let denominator = tf + BM25_K1 * (1.0 - BM25_B + BM25_B * doc_len_norm);

            score += idf * numerator / denominator;
        }

        // Boost for documentation presence
        if parsed.module_doc.is_some() {
            score *= 1.1;
        }

        score
    }

    /// Calculate inverse document frequency
    fn idf(&self, term: &str) -> f64 {
        let doc_freq = self.doc_freq.get(term).copied().unwrap_or(1);
        let n = self.total_docs.max(doc_freq);

        ((n as f64 - doc_freq as f64 + 0.5) / (doc_freq as f64 + 0.5) + 1.0).ln()
    }

    /// Count term frequency in parsed file
    fn term_frequency(&self, parsed: &ParsedFile, term: &str) -> f64 {
        let mut count = 0.0;
        let term_lower = term.to_lowercase();

        // Count in symbol names
        for sym in &parsed.symbols {
            if sym.name.to_lowercase().contains(&term_lower) {
                count += 3.0; // Name matches are weighted higher
            }
            if sym.signature.to_lowercase().contains(&term_lower) {
                count += 1.0;
            }
            if let Some(doc) = &sym.documentation {
                if doc.to_lowercase().contains(&term_lower) {
                    count += 0.5;
                }
            }
        }

        // Count in module documentation
        if let Some(doc) = &parsed.module_doc {
            let matches = doc.to_lowercase().matches(&term_lower).count();
            count += matches as f64 * 0.5;
        }

        count
    }

    /// Check if a symbol matches the query
    fn symbol_matches(&self, symbol: &Symbol, query_terms: &[String]) -> bool {
        let name_lower = symbol.name.to_lowercase();
        let sig_lower = symbol.signature.to_lowercase();

        query_terms.iter().any(|term| {
            let term_lower = term.to_lowercase();
            name_lower.contains(&term_lower) || sig_lower.contains(&term_lower)
        })
    }

    /// Build index from files (call this before searching for better results)
    pub async fn build_index(&mut self, files: &[PathBuf]) -> Result<()> {
        self.total_docs = files.len();
        let mut total_len = 0;
        let mut term_doc_freq: HashMap<String, usize> = HashMap::new();

        for path in files {
            if let Some(content) = read_query_source(path, self.discovered).await {
                total_len += estimate_content_tokens(&content);
                let terms = tokenize(&content);

                // Count unique terms per document
                let mut seen = std::collections::HashSet::new();
                for term in terms {
                    if seen.insert(term.clone()) {
                        *term_doc_freq.entry(term).or_default() += 1;
                    }
                }
            }
        }

        self.avg_doc_len = if self.total_docs > 0 {
            total_len as f64 / self.total_docs as f64
        } else {
            0.0
        };

        self.doc_freq = term_doc_freq;

        Ok(())
    }
}

impl Default for CodeQueryEngine {
    fn default() -> Self {
        Self::new()
    }
}

/// Simple tokenizer for code search
fn tokenize(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|s| !s.is_empty() && s.len() > 1)
        .map(|s| s.to_string())
        .collect()
}

/// Find symbols related to a query across multiple files, returning
/// `(kept_symbols, total_matches, truncated)`.
pub async fn find_related_symbols_with_meta(
    query: &str,
    files: &[PathBuf],
    max_results: usize,
) -> Result<(Vec<(PathBuf, Symbol)>, usize, bool)> {
    let mut engine = CodeQueryEngine::new();
    // Callers pass the introspection walk, not one user-named file.
    engine.set_discovered_sources(true);
    engine.build_index(files).await?;
    let budget = TokenBudget::new(usize::MAX); // No budget limit for this search

    let results = engine.search(query, files, &budget).await?;

    let mut all_symbols = Vec::new();
    for result in results.results {
        for symbol in result.matched_symbols {
            all_symbols.push((result.path.clone(), symbol));
        }
    }

    let total_matches = all_symbols.len();
    let truncated = total_matches > max_results || results.budget_dropped_files > 0;
    // `search` returns results in relevance order, so this keeps the
    // symbols of the most relevant files.
    all_symbols.truncate(max_results);

    Ok((all_symbols, total_matches, truncated))
}

/// Find symbols related to a query across multiple files
pub async fn find_related_symbols(
    query: &str,
    files: &[PathBuf],
    max_results: usize,
) -> Result<Vec<(PathBuf, Symbol)>> {
    Ok(find_related_symbols_with_meta(query, files, max_results)
        .await?
        .0)
}

/// Extract keywords from a natural language query
pub fn extract_keywords(query: &str) -> Vec<String> {
    // Remove common stop words
    let stop_words: std::collections::HashSet<&str> = [
        "the", "a", "an", "is", "are", "was", "were", "be", "been", "being", "have", "has", "had",
        "do", "does", "did", "will", "would", "could", "should", "may", "might", "must", "shall",
        "can", "need", "dare", "ought", "used", "to", "of", "in", "for", "on", "with", "at", "by",
        "from", "as", "into", "through", "during", "before", "after", "above", "below", "between",
        "under", "and", "but", "or", "yet", "so", "if", "because", "although", "though", "while",
        "where", "when", "that", "which", "who", "whom", "whose", "what", "this", "these", "those",
        "i", "you", "he", "she", "it", "we", "they", "me", "him", "her", "us", "them", "my",
        "your", "his", "its", "our", "their", "how", "does", "work", "use", "using", "get",
    ]
    .iter()
    .cloned()
    .collect();

    tokenize(query)
        .into_iter()
        .filter(|t| !stop_words.contains(t.as_str()))
        .collect()
}

#[cfg(test)]
#[path = "../../../tests/unit/tools/introspect/query/query_test.rs"]
mod tests;
