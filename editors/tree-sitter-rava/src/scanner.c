#include "tree_sitter/parser.h"
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

enum TokenType {
  NEWLINE,
  INDENT,
  DEDENT,
  SHARED_IS,
  EQUALITY_WORD,
  GREATER_WORD,
  LESS_WORD,
};

#define MAX_INDENT_DEPTH 128

typedef struct {
  uint16_t indents[MAX_INDENT_DEPTH + 1];
  uint16_t length;
  uint16_t pending_dedents;
  bool pending_indent;
} Scanner;

void *tree_sitter_rava_external_scanner_create(void) {
  Scanner *scanner = calloc(1, sizeof(Scanner));
  scanner->length = 1;
  scanner->indents[0] = 0;
  return scanner;
}

void tree_sitter_rava_external_scanner_destroy(void *payload) {
  free(payload);
}

unsigned tree_sitter_rava_external_scanner_serialize(void *payload, char *buffer) {
  Scanner *scanner = payload;
  unsigned size = 0;
  buffer[size++] = (char)scanner->length;
  buffer[size++] = (char)scanner->pending_dedents;
  buffer[size++] = scanner->pending_indent ? 1 : 0;
  for (uint16_t i = 0; i < scanner->length; ++i) {
    if (size + 2 > TREE_SITTER_SERIALIZATION_BUFFER_SIZE) break;
    buffer[size++] = (char)(scanner->indents[i] & 0xff);
    buffer[size++] = (char)(scanner->indents[i] >> 8);
  }
  return size;
}

void tree_sitter_rava_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  Scanner *scanner = payload;
  scanner->length = 1;
  scanner->indents[0] = 0;
  scanner->pending_dedents = 0;
  scanner->pending_indent = false;
  if (length < 3) return;

  uint16_t wanted = (uint8_t)buffer[0];
  scanner->pending_dedents = (uint8_t)buffer[1];
  scanner->pending_indent = buffer[2] != 0;
  unsigned offset = 3;
  if (wanted == 0 || wanted > MAX_INDENT_DEPTH + 1) return;
  scanner->length = 0;
  while (scanner->length < wanted && offset + 1 < length) {
    uint16_t low = (uint8_t)buffer[offset++];
    uint16_t high = (uint8_t)buffer[offset++];
    scanner->indents[scanner->length++] = (uint16_t)(low | (high << 8));
  }
  if (scanner->length == 0) {
    scanner->length = 1;
    scanner->indents[0] = 0;
  }
}

static void advance(TSLexer *lexer) {
  lexer->advance(lexer, false);
}

static bool consume_newline(TSLexer *lexer) {
  if (lexer->lookahead == '\r') {
    advance(lexer);
    if (lexer->lookahead == '\n') advance(lexer);
    return true;
  }
  if (lexer->lookahead == '\n') {
    advance(lexer);
    return true;
  }
  return false;
}

static bool word_character(int32_t c) {
  return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
    (c >= '0' && c <= '9') || c == '_';
}

static bool consume_word(TSLexer *lexer, const char *word) {
  for (const char *c = word; *c; c++) {
    if (lexer->lookahead != *c) return false;
    advance(lexer);
  }
  return !word_character(lexer->lookahead);
}

// Look ahead through trivia, keeping the token end at the contextual word.
// Newlines are consumed later by the ordinary layout/soft-newline productions.
static void skip_trivia(TSLexer *lexer) {
  for (;;) {
    if (lexer->lookahead == ' ' || lexer->lookahead == '\t' ||
        lexer->lookahead == '\n' || lexer->lookahead == '\r') {
      advance(lexer);
    } else if (lexer->lookahead == '#') {
      while (!lexer->eof(lexer) && lexer->lookahead != '\n' && lexer->lookahead != '\r') advance(lexer);
    } else {
      return;
    }
  }
}

static bool contextual_word(TSLexer *lexer, const bool *valid_symbols) {
  while (lexer->lookahead == ' ' || lexer->lookahead == '\t') lexer->advance(lexer, true);
  if (valid_symbols[EQUALITY_WORD] && lexer->lookahead == 'e') {
    if (!consume_word(lexer, "equal")) return false;
    lexer->mark_end(lexer);
    skip_trivia(lexer);
    if (!consume_word(lexer, "to")) return false;
    lexer->result_symbol = EQUALITY_WORD;
    return true;
  }
  // `greater` and `less` are comparison words only before `than`.
  if (valid_symbols[GREATER_WORD] && lexer->lookahead == 'g') {
    if (!consume_word(lexer, "greater")) return false;
    lexer->mark_end(lexer);
    skip_trivia(lexer);
    if (!consume_word(lexer, "than")) return false;
    lexer->result_symbol = GREATER_WORD;
    return true;
  }
  if (valid_symbols[LESS_WORD] && lexer->lookahead == 'l') {
    if (!consume_word(lexer, "less")) return false;
    lexer->mark_end(lexer);
    skip_trivia(lexer);
    if (!consume_word(lexer, "than")) return false;
    lexer->result_symbol = LESS_WORD;
    return true;
  }
  if (valid_symbols[SHARED_IS] && lexer->lookahead == 'i') {
    if (!consume_word(lexer, "is")) return false;
    lexer->mark_end(lexer);
    skip_trivia(lexer);
    int32_t first = lexer->lookahead;
    if ((first >= '0' && first <= '9') || first == '"' || first == '(' || first == '[') {
      lexer->result_symbol = SHARED_IS;
      return true;
    }
    if (!((first >= 'a' && first <= 'z') || (first >= 'A' && first <= 'Z') || first == '_')) return false;
    char word[16] = {0};
    unsigned length = 0;
    while (word_character(lexer->lookahead)) {
      if (length < sizeof(word) - 1) word[length++] = (char)lexer->lookahead;
      advance(lexer);
    }
    const char *continuations[] = {"is", "plus", "minus", "times", "divided", "satisfies",
      "must", "should", "and", "or", "then", "otherwise"};
    for (unsigned i = 0; i < sizeof(continuations) / sizeof(continuations[0]); i++) {
      if (!strcmp(word, continuations[i])) return false;
    }
    lexer->result_symbol = SHARED_IS;
    return true;
  }
  return false;
}

bool tree_sitter_rava_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid_symbols) {
  Scanner *scanner = payload;

  if (scanner->pending_dedents > 0 && valid_symbols[DEDENT]) {
    scanner->pending_dedents--;
    lexer->result_symbol = DEDENT;
    return true;
  }
  if (scanner->pending_indent && valid_symbols[INDENT]) {
    scanner->pending_indent = false;
    lexer->result_symbol = INDENT;
    return true;
  }

  if (lexer->eof(lexer)) {
    if (scanner->length > 1 && valid_symbols[DEDENT]) {
      scanner->length--;
      lexer->result_symbol = DEDENT;
      return true;
    }
    return false;
  }

  if ((valid_symbols[SHARED_IS] || valid_symbols[EQUALITY_WORD] || valid_symbols[GREATER_WORD] ||
       valid_symbols[LESS_WORD]) &&
      lexer->lookahead != '\n' && lexer->lookahead != '\r') {
    return contextual_word(lexer, valid_symbols);
  }

  if (!valid_symbols[NEWLINE] || (lexer->lookahead != '\n' && lexer->lookahead != '\r')) {
    return false;
  }

  if (!consume_newline(lexer)) return false;

  uint16_t indent = 0;
  while (lexer->lookahead == ' ') {
    if (indent < UINT16_MAX) indent++;
    advance(lexer);
  }
  lexer->mark_end(lexer);

  // Blank and comment-only lines do not change the block stack. Their
  // following newline will be scanned separately, preserving comment tokens.
  if (lexer->lookahead == '\n' || lexer->lookahead == '\r' || lexer->lookahead == '#') {
    lexer->result_symbol = NEWLINE;
    return true;
  }

  uint16_t current = scanner->indents[scanner->length - 1];
  if (indent > current) {
    if (scanner->length < MAX_INDENT_DEPTH + 1) {
      scanner->indents[scanner->length++] = indent;
      scanner->pending_indent = true;
    }
  } else if (indent < current) {
    uint16_t popped = 0;
    while (scanner->length > 1 && indent < scanner->indents[scanner->length - 1]) {
      scanner->length--;
      popped++;
    }
    scanner->pending_dedents = popped;
    if (indent > scanner->indents[scanner->length - 1] && scanner->length < MAX_INDENT_DEPTH + 1) {
      scanner->indents[scanner->length++] = indent;
      scanner->pending_indent = true;
    }
  }

  lexer->result_symbol = NEWLINE;
  return true;
}
