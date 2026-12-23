//! Small lexical highlighter for fenced code.
//!
//! GitHub colours code with full grammars. A README's snippets are short, and
//! comments, strings, keywords, constants, and calls carry nearly all of what
//! the colour is for, so one table-driven scanner covers the common languages
//! without a grammar engine or its hundreds of kilobytes of definitions. A
//! language it does not know is left plain rather than guessed at.

/// What a stretch of code is, for colouring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Plain,
    Comment,
    String,
    Keyword,
    Constant,
    Function,
    Tag,
    Variable,
    Inserted,
    Deleted,
}

type Tokens = Vec<(usize, Token)>;

#[derive(Clone, Copy, Default)]
struct Syntax {
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    /// Quotes that end on their own line.
    quotes: &'static [char],
    /// Delimiters of strings that may run over several lines.
    long_quotes: &'static [&'static str],
    keywords: &'static str,
    constants: &'static str,
    /// Colour a name directly before `(` as a call.
    calls: bool,
    ignore_case: bool,
    /// Colour `$name` and `${name}`.
    dollar_variables: bool,
    /// Colour the name before this character as a key.
    key: Option<char>,
}

const C_LIKE: &str = "auto break case char class const constexpr continue default delete do double else enum explicit extern float for friend goto if inline int long namespace new operator private protected public register return short signed sizeof static struct switch template this throw try catch typedef typename union unsigned using virtual void volatile while bool override final include define ifdef ifndef endif pragma";
const SCRIPT: &str = "abstract any as async await boolean break case catch class const continue debugger declare default delete do else enum export extends finally for from function get if implements import in infer instanceof interface keyof let namespace new number of private protected public readonly return satisfies set static string super switch this throw try type typeof unknown var void while with yield never";

fn syntax(language: &str) -> Option<Syntax> {
    let slashes = Syntax {
        line_comments: &["//"],
        block_comment: Some(("/*", "*/")),
        quotes: &['"', '\''],
        calls: true,
        ..Syntax::default()
    };
    let hashes = Syntax {
        line_comments: &["#"],
        quotes: &['"', '\''],
        calls: true,
        ..Syntax::default()
    };
    Some(match language {
        "rust" | "rs" => Syntax {
            quotes: &['"'],
            keywords: "as async await break const continue crate dyn else enum extern fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait type union unsafe use where while bool char str u8 u16 u32 u64 u128 usize i8 i16 i32 i64 i128 isize f32 f64",
            constants: "true false None Some Ok Err",
            ..slashes
        },
        "js" | "javascript" | "jsx" | "mjs" | "cjs" | "ts" | "typescript" | "tsx" | "mts"
        | "svelte" | "vue" => Syntax {
            long_quotes: &["`"],
            keywords: SCRIPT,
            constants: "true false null undefined NaN Infinity",
            ..slashes
        },
        "c" | "h" | "cpp" | "c++" | "cc" | "hpp" | "objc" | "objective-c" | "glsl" | "cuda" => {
            Syntax {
                keywords: C_LIKE,
                constants: "true false NULL nullptr",
                ..slashes
            }
        }
        "java" | "kotlin" | "kt" | "scala" | "groovy" | "gradle" | "cs" | "csharp" | "c#"
        | "dart" => Syntax {
            long_quotes: &["\"\"\""],
            keywords: "abstract as assert async await base boolean break byte case catch char class const continue data decimal def default do double else enum extends final finally float for foreach fun get if implements import in instanceof int interface internal is lazy let long match namespace new object open operator out override package private protected public readonly record ref return sealed set short static string super suspend switch synchronized this throw throws trait try typeof using val var virtual void volatile when where while with yield",
            constants: "true false null",
            ..slashes
        },
        "go" | "golang" => Syntax {
            long_quotes: &["`"],
            keywords: "break case chan const continue default defer else fallthrough for func go goto if import interface map package range return select struct switch type var string int int8 int16 int32 int64 uint uint8 uint16 uint32 uint64 byte rune bool error float32 float64 any",
            constants: "true false nil iota",
            ..slashes
        },
        "swift" => Syntax {
            quotes: &['"'],
            long_quotes: &["\"\"\""],
            keywords: "actor as associatedtype async await break case catch class continue default defer deinit do else enum extension fallthrough fileprivate final for func guard if import in init inout internal is lazy let mutating open operator override private protocol public repeat return self Self some static struct subscript super switch throw throws try typealias var weak where while",
            constants: "true false nil",
            ..slashes
        },
        "php" => Syntax {
            line_comments: &["//", "#"],
            keywords: "abstract and array as break case catch class clone const continue declare default do echo else elseif extends final finally fn for foreach function global if implements include instanceof interface match namespace new or print private protected public readonly require return static switch throw trait try use var while yield",
            constants: "true false null",
            dollar_variables: true,
            ..slashes
        },
        "zig" => Syntax {
            keywords: "align allowzero and anytype asm async await break catch comptime const continue defer else enum errdefer error export extern fn for if inline noalias nosuspend or orelse packed pub resume return struct suspend switch test threadlocal try union unreachable usingnamespace var volatile while",
            constants: "true false null undefined",
            ..slashes
        },
        "py" | "python" | "python3" | "starlark" | "bazel" => Syntax {
            long_quotes: &["\"\"\"", "'''"],
            keywords: "and as assert async await break class continue def del elif else except finally for from global if import in is lambda match nonlocal not or pass raise return try while with yield",
            constants: "True False None self",
            ..hashes
        },
        "rb" | "ruby" | "crystal" => Syntax {
            keywords: "alias and begin break case class def defined? do else elsif end ensure for if in module next not or redo rescue retry return self super then undef unless until when while yield require attr_accessor attr_reader",
            constants: "true false nil",
            ..hashes
        },
        "ex" | "elixir" | "exs" => Syntax {
            long_quotes: &["\"\"\""],
            keywords: "after alias and case catch cond def defmodule defp defstruct do else end fn for if import in not or quote raise receive require rescue try unless use when with",
            constants: "true false nil",
            ..hashes
        },
        "r" | "julia" | "jl" | "nim" | "perl" | "pl" => Syntax {
            keywords: "and begin break const continue do else elseif elsif end export for foreach function if import in let local my next not or our package proc repeat return struct sub then unless use using var while",
            constants: "true false TRUE FALSE NULL nothing nil",
            ..hashes
        },
        "sh" | "bash" | "zsh" | "shell" | "fish" | "ksh" | "powershell" | "ps1" | "pwsh"
        | "nushell" | "nu" => Syntax {
            keywords: "if then else elif fi for in do done while until case esac function return select end begin param foreach",
            constants: "alias bg bind cd command echo eval exec exit export false kill printf pwd read set shift source test trap true type ulimit umask unalias unset wait local declare readonly",
            dollar_variables: true,
            calls: false,
            ..hashes
        },
        "dockerfile" | "docker" => Syntax {
            keywords: "FROM RUN CMD LABEL EXPOSE ENV ADD COPY ENTRYPOINT VOLUME USER WORKDIR ARG ONBUILD STOPSIGNAL HEALTHCHECK SHELL AS",
            dollar_variables: true,
            calls: false,
            ..hashes
        },
        "make" | "makefile" | "cmake" | "just" | "justfile" => Syntax {
            keywords: "ifeq ifneq ifdef ifndef else endif include define endef export if endif foreach endforeach function endfunction set",
            dollar_variables: true,
            calls: language == "cmake",
            ..hashes
        },
        "nix" => Syntax {
            block_comment: Some(("/*", "*/")),
            quotes: &['"'],
            long_quotes: &["''"],
            keywords: "assert else if import in inherit let or rec then with",
            constants: "true false null",
            calls: false,
            ..hashes
        },
        "yaml" | "yml" => Syntax {
            constants: "true false null yes no on off",
            calls: false,
            key: Some(':'),
            ..hashes
        },
        "toml" | "ini" | "cfg" | "conf" | "editorconfig" | "properties" | "gitconfig" => Syntax {
            line_comments: &["#", ";"],
            long_quotes: &["\"\"\"", "'''"],
            constants: "true false",
            calls: false,
            key: Some('='),
            ..hashes
        },
        "json" | "json5" | "jsonc" | "json-with-comments" => Syntax {
            constants: "true false null",
            calls: false,
            key: Some(':'),
            ..slashes
        },
        "hcl" | "terraform" | "tf" | "proto" | "protobuf" | "graphql" | "gql" => Syntax {
            line_comments: &["#", "//"],
            keywords: "resource variable provider module output data locals terraform message service rpc returns enum oneof optional repeated required import package option syntax type query mutation subscription input interface union scalar fragment on extend implements",
            constants: "true false null",
            ..slashes
        },
        "css" | "scss" | "sass" | "less" => Syntax {
            line_comments: if language == "css" { &[] } else { &["//"] },
            keywords: "@import @media @use @include @mixin @apply @layer @theme @tailwind @font-face @keyframes @supports !important",
            key: Some(':'),
            ..slashes
        },
        "sql" | "postgresql" | "mysql" | "sqlite" => Syntax {
            line_comments: &["--"],
            keywords: "add all alter and as asc between by case constraint create cross database default delete desc distinct drop else end exists foreign from full group having if in index inner insert into is join key left like limit not null offset on or order outer primary references returning right select set table then union unique update using values view when where with int integer text varchar boolean",
            constants: "true false",
            ignore_case: true,
            ..slashes
        },
        "lua" => Syntax {
            line_comments: &["--"],
            block_comment: Some(("--[[", "]]")),
            long_quotes: &["[["],
            keywords: "and break do else elseif end for function goto if in local not or repeat return then until while",
            constants: "true false nil",
            ..slashes
        },
        "haskell" | "hs" | "elm" | "purescript" => Syntax {
            line_comments: &["--"],
            block_comment: Some(("{-", "-}")),
            quotes: &['"'],
            keywords: "case class data deriving do else foreign if import in infix infixl infixr instance let module newtype of qualified then type where",
            constants: "True False Nothing Just",
            calls: false,
            ..slashes
        },
        "clojure" | "clj" | "lisp" | "scheme" | "elisp" | "emacs-lisp" | "racket" => Syntax {
            line_comments: &[";"],
            quotes: &['"'],
            keywords: "def defn defun defmacro defvar defcustom fn if let let* loop ns lambda setq cond when unless require use-package",
            constants: "true false nil t",
            calls: false,
            ..Syntax::default()
        },
        "vim" | "viml" | "vimscript" => Syntax {
            quotes: &['\''],
            line_comments: &["\""],
            keywords: "let set if else elseif endif function endfunction call autocmd augroup command nnoremap inoremap vnoremap nmap imap map noremap execute return for endfor while endwhile silent source colorscheme syntax filetype",
            calls: true,
            ..Syntax::default()
        },
        _ => return None,
    })
}

/// Colour a block's lines. Every line's token lengths add up to its length.
pub(super) fn highlight(language: &str, lines: &[&str]) -> Vec<Tokens> {
    let language = language.to_ascii_lowercase();
    match language.as_str() {
        "diff" | "patch" => return lines.iter().map(|line| diff_line(line)).collect(),
        "html" | "xml" | "xhtml" | "svg" | "plist" | "htm" => return markup(lines),
        "console" | "shell-session" | "shellsession" | "terminal" => return session(lines),
        _ => {}
    }
    let Some(syntax) = syntax(&language) else {
        return lines
            .iter()
            .map(|line| vec![(line.len(), Token::Plain)])
            .collect();
    };
    let mut open = None;
    lines
        .iter()
        .map(|line| scan(line, &syntax, &mut open))
        .collect()
}

fn push(tokens: &mut Tokens, length: usize, token: Token) {
    if length == 0 {
        return;
    }
    match tokens.last_mut() {
        Some((previous, kind)) if *kind == token => *previous += length,
        _ => tokens.push((length, token)),
    }
}

/// A comment or string still open at the end of a line: what closes it.
type Open = Option<(&'static str, Token)>;

fn scan(line: &str, syntax: &Syntax, open: &mut Open) -> Tokens {
    let mut tokens = Tokens::new();
    let mut cursor = 0;
    let listed = |list: &str, word: &str| {
        list.split(' ')
            .any(|entry| entry == word || (syntax.ignore_case && entry.eq_ignore_ascii_case(word)))
    };

    'line: while cursor < line.len() {
        let rest = &line[cursor..];
        if let Some((closer, token)) = *open {
            let length = rest.find(closer).map(|end| end + closer.len());
            if length.is_some() {
                *open = None;
            }
            let length = length.unwrap_or(rest.len());
            push(&mut tokens, length, token);
            cursor += length;
            continue;
        }

        let previous = line[..cursor].chars().next_back();
        if let Some((opener, closer)) = syntax.block_comment
            && rest.starts_with(opener)
        {
            push(&mut tokens, opener.len(), Token::Comment);
            cursor += opener.len();
            *open = Some((closer, Token::Comment));
            continue;
        }
        for marker in syntax.line_comments {
            // `$#`, `a#b`, and the `//` in a URL are not comments.
            let starts = !matches!(*marker, "#" | ";" | "//")
                || previous.is_none_or(|previous| {
                    previous.is_whitespace() || (*marker != "#" && previous != ':')
                });
            if rest.starts_with(marker) && starts {
                push(&mut tokens, rest.len(), Token::Comment);
                break 'line;
            }
        }
        for quote in syntax.long_quotes {
            if rest.starts_with(quote) {
                push(&mut tokens, quote.len(), Token::String);
                cursor += quote.len();
                *open = Some((if *quote == "[[" { "]]" } else { quote }, Token::String));
                continue 'line;
            }
        }

        let Some(first) = rest.chars().next() else {
            break;
        };
        if syntax.quotes.contains(&first) {
            let mut escaped = false;
            let end = rest.char_indices().skip(1).find(|(_, character)| {
                let closes = *character == first && !escaped;
                escaped = *character == '\\' && !escaped;
                closes
            });
            // An unpaired quote is an apostrophe or a lifetime, not a string.
            let length = end.map_or(first.len_utf8(), |(end, _)| end + first.len_utf8());
            let token = match (end, syntax.key) {
                (None, _) => Token::Plain,
                (Some(_), Some(key)) if rest[length..].trim_start().starts_with(key) => Token::Tag,
                _ => Token::String,
            };
            push(&mut tokens, length, token);
            cursor += length;
            continue;
        }
        if first == '$' && syntax.dollar_variables {
            let name = &rest[1..];
            let length = if name.starts_with('{') {
                name.find('}').map_or(1, |end| end + 2)
            } else {
                1 + word_length(name, false)
            };
            push(&mut tokens, length, Token::Variable);
            cursor += length;
            continue;
        }
        if first.is_ascii_digit() {
            let length = rest
                .find(|character: char| {
                    !(character.is_ascii_alphanumeric() || matches!(character, '.' | '_'))
                })
                .unwrap_or(rest.len());
            push(&mut tokens, length, Token::Constant);
            cursor += length;
            continue;
        }
        if first.is_alphabetic() || matches!(first, '_' | '@' | '!') {
            let dashes = syntax.key.is_some();
            let length = first.len_utf8() + word_length(&rest[first.len_utf8()..], dashes);
            let word = &rest[..length];
            let after = &rest[length..];
            let in_path = matches!(previous, Some('-' | '/' | '.')) || after.starts_with('-');
            let at_start = line[..cursor]
                .trim_start_matches([' ', '\t', '-'])
                .is_empty();
            let token = if syntax
                .key
                .is_some_and(|key| at_start && after.trim_start().starts_with(key))
            {
                Token::Tag
            } else if !in_path && listed(syntax.keywords, word) {
                Token::Keyword
            } else if !in_path && listed(syntax.constants, word) {
                Token::Constant
            } else if syntax.calls && (after.starts_with('(') || after.starts_with("!(")) {
                Token::Function
            } else {
                Token::Plain
            };
            push(&mut tokens, length, token);
            cursor += length;
            continue;
        }
        push(&mut tokens, first.len_utf8(), Token::Plain);
        cursor += first.len_utf8();
    }
    tokens
}

fn word_length(text: &str, dashes: bool) -> usize {
    text.find(|character: char| {
        !(character.is_alphanumeric() || character == '_' || (dashes && character == '-'))
    })
    .unwrap_or(text.len())
}

fn diff_line(line: &str) -> Tokens {
    let token = match line.as_bytes().first() {
        Some(b'+') => Token::Inserted,
        Some(b'-') => Token::Deleted,
        Some(b'@') => Token::Function,
        _ => Token::Plain,
    };
    vec![(line.len(), token)]
}

/// A terminal transcript: commands follow a prompt, everything else is output.
fn session(lines: &[&str]) -> Vec<Tokens> {
    let shell = syntax("sh").unwrap_or_default();
    lines
        .iter()
        .map(|line| {
            let indent = line.len() - line.trim_start().len();
            let prompt = &line[indent..];
            if !(prompt.starts_with("$ ") || prompt.starts_with("% ") || prompt.starts_with("> ")) {
                return vec![(line.len(), Token::Plain)];
            }
            let mut tokens = vec![(indent + 2, Token::Plain)];
            for (length, token) in scan(&line[indent + 2..], &shell, &mut None) {
                push(&mut tokens, length, token);
            }
            tokens
        })
        .collect()
}

fn markup(lines: &[&str]) -> Vec<Tokens> {
    let mut comment = false;
    let mut in_tag = false;
    lines
        .iter()
        .map(|line| {
            let mut tokens = Tokens::new();
            let mut cursor = 0;
            while cursor < line.len() {
                let rest = &line[cursor..];
                let (length, token) = if comment || rest.starts_with("<!--") {
                    let end = rest.find("-->").map(|end| end + 3);
                    comment = end.is_none();
                    (end.unwrap_or(rest.len()), Token::Comment)
                } else if in_tag {
                    if rest.starts_with('>') {
                        in_tag = false;
                        (1, Token::Plain)
                    } else if let Some(quote) = rest.chars().next().filter(|c| "\"'".contains(*c)) {
                        let end = rest[1..].find(quote).map_or(rest.len(), |end| end + 2);
                        (end, Token::String)
                    } else {
                        match word_length(rest, true) {
                            0 => (rest.chars().next().map_or(1, char::len_utf8), Token::Plain),
                            length => (length, Token::Function),
                        }
                    }
                } else if let Some(inside) = rest.strip_prefix('<') {
                    in_tag = true;
                    let slash = usize::from(inside.starts_with(['/', '!', '?']));
                    let name = word_length(&inside[slash..], true);
                    push(&mut tokens, 1 + slash, Token::Plain);
                    cursor += 1 + slash;
                    (name, Token::Tag)
                } else {
                    (rest.find('<').unwrap_or(rest.len()), Token::Plain)
                };
                push(&mut tokens, length, token);
                cursor += length;
            }
            tokens
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(language: &str, line: &str) -> Vec<(String, Token)> {
        let mut cursor = 0;
        highlight(language, &[line])
            .remove(0)
            .into_iter()
            .map(|(length, token)| {
                let text = line[cursor..cursor + length].to_string();
                cursor += length;
                (text, token)
            })
            .collect()
    }

    #[test]
    fn code_is_split_into_the_parts_worth_colouring() {
        let tokens = tokens("rust", "let x = \"a\"; // note");
        assert!(tokens.contains(&("let".into(), Token::Keyword)));
        assert!(tokens.contains(&("\"a\"".into(), Token::String)));
        assert!(tokens.contains(&("// note".into(), Token::Comment)));
    }

    #[test]
    fn a_url_or_an_apostrophe_does_not_start_a_comment_or_a_string() {
        let tokens = tokens("sh", "curl https://example.com/#a don't # real");
        assert_eq!(tokens.last(), Some(&("# real".into(), Token::Comment)));
        assert!(!tokens.iter().any(|(_, token)| *token == Token::String));
    }

    #[test]
    fn a_comment_stays_open_across_lines() {
        let lines = highlight("js", &["/* one", "two */ let"]);
        assert_eq!(lines[0], vec![(6, Token::Comment)]);
        assert_eq!(lines[1][0], (6, Token::Comment));
    }

    #[test]
    fn tokens_always_cover_their_line() {
        let source = [
            "<a href=\"é\">x</a>",
            "$ echo ${A} 'ü'",
            "\"open",
            "key: 1.5 # ✓",
            "",
            "+ add",
        ];
        for language in [
            "html", "sh", "console", "yaml", "json", "diff", "lua", "none",
        ] {
            for (line, tokens) in source.iter().zip(highlight(language, &source)) {
                let covered: usize = tokens.iter().map(|(length, _)| length).sum();
                assert_eq!(covered, line.len(), "{language}: {line}");
            }
        }
    }
}
