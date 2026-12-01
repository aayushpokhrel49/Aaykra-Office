//! A small spreadsheet formula compiler and evaluator.
//!
//! Formulas are parsed into an expression tree and evaluated lazily against a
//! workbook. Formula cells are memoised per recalculation pass and cycles are
//! detected with an explicit evaluation stack, so a malformed workbook can
//! never recurse without bound.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use office_core::{CellCoord, CellError, CellValue, MAX_COLS, MAX_ROWS, Sheet, Workbook, parse_cell_ref};

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
    Error(CellError),
    Array(Vec<Value>),
}

impl Value {
    fn from_cell(value: &CellValue) -> Self {
        match value {
            CellValue::Empty => Self::Empty,
            CellValue::Number(number) => Self::Number(*number),
            CellValue::Text(text) => Self::Text(text.clone()),
            CellValue::Bool(flag) => Self::Bool(*flag),
            CellValue::Error(error) => Self::Error(*error),
        }
    }

    fn to_cell(&self) -> CellValue {
        match self {
            Self::Empty => CellValue::Empty,
            Self::Number(number) => CellValue::Number(*number),
            Self::Text(text) => CellValue::Text(text.clone()),
            Self::Bool(flag) => CellValue::Bool(*flag),
            Self::Error(error) => CellValue::Error(*error),
            Self::Array(values) => values
                .first()
                .map(Value::to_cell)
                .unwrap_or(CellValue::Empty),
        }
    }

    fn display(&self) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Number(number) => office_core::format_general(*number),
            Self::Text(text) => text.clone(),
            Self::Bool(flag) => {
                if *flag {
                    "TRUE".into()
                } else {
                    "FALSE".into()
                }
            }
            Self::Error(error) => error.as_str().to_string(),
            Self::Array(values) => values
                .first()
                .map(Value::display)
                .unwrap_or_default(),
        }
    }

    fn number(&self) -> Result<f64, CellError> {
        match self {
            Self::Empty => Ok(0.0),
            Self::Number(number) => Ok(*number),
            Self::Bool(flag) => Ok(if *flag { 1.0 } else { 0.0 }),
            Self::Text(text) => text
                .trim()
                .parse::<f64>()
                .map_err(|_| CellError::Value),
            Self::Error(error) => Err(*error),
            Self::Array(_) => Err(CellError::Value),
        }
    }

    fn truthy(&self) -> Result<bool, CellError> {
        match self {
            Self::Empty => Ok(false),
            Self::Bool(flag) => Ok(*flag),
            Self::Number(number) => Ok(*number != 0.0),
            Self::Text(text) => Ok(!text.is_empty()),
            Self::Error(error) => Err(*error),
            Self::Array(_) => Err(CellError::Value),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CellRef {
    sheet: Option<String>,
    coord: CellCoord,
}

#[derive(Clone, Debug)]
enum Expr {
    Literal(Value),
    Ref(CellRef),
    Range(CellRef, CellRef),
    Name(String),
    Unary(UnaryOp, Box<Expr>),
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    Function(String, Vec<Expr>),
}

#[derive(Clone, Copy, Debug)]
enum UnaryOp {
    Plus,
    Minus,
    Percent,
}

#[derive(Clone, Copy, Debug)]
enum BinaryOp {
    Add,
    Subtract,
    Multiply,
    Divide,
    Power,
    Concat,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    Text(String),
    Ident(String),
    LeftParen,
    RightParen,
    Comma,
    Bang,
    Colon,
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    Ampersand,
    Percent,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

fn tokenize(source: &str) -> Result<Vec<Token>, CellError> {
    let chars: Vec<char> = source.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        if ch.is_whitespace() {
            index += 1;
            continue;
        }
        match ch {
            '(' => {
                tokens.push(Token::LeftParen);
                index += 1;
            }
            ')' => {
                tokens.push(Token::RightParen);
                index += 1;
            }
            ',' => {
                tokens.push(Token::Comma);
                index += 1;
            }
            '!' => {
                tokens.push(Token::Bang);
                index += 1;
            }
            ':' => {
                tokens.push(Token::Colon);
                index += 1;
            }
            '+' => {
                tokens.push(Token::Plus);
                index += 1;
            }
            '-' => {
                tokens.push(Token::Minus);
                index += 1;
            }
            '*' => {
                tokens.push(Token::Star);
                index += 1;
            }
            '/' => {
                tokens.push(Token::Slash);
                index += 1;
            }
            '^' => {
                tokens.push(Token::Caret);
                index += 1;
            }
            '&' => {
                tokens.push(Token::Ampersand);
                index += 1;
            }
            '%' => {
                tokens.push(Token::Percent);
                index += 1;
            }
            '=' => {
                tokens.push(Token::Equal);
                index += 1;
            }
            '<' => {
                if chars.get(index + 1) == Some(&'=') {
                    tokens.push(Token::LessEqual);
                    index += 2;
                } else if chars.get(index + 1) == Some(&'>') {
                    tokens.push(Token::NotEqual);
                    index += 2;
                } else {
                    tokens.push(Token::Less);
                    index += 1;
                }
            }
            '>' => {
                if chars.get(index + 1) == Some(&'=') {
                    tokens.push(Token::GreaterEqual);
                    index += 2;
                } else {
                    tokens.push(Token::Greater);
                    index += 1;
                }
            }
            '"' => {
                index += 1;
                let mut text = String::new();
                let mut closed = false;
                while index < chars.len() {
                    let current = chars[index];
                    if current == '"' {
                        if chars.get(index + 1) == Some(&'"') {
                            text.push('"');
                            index += 2;
                        } else {
                            index += 1;
                            closed = true;
                            break;
                        }
                    } else {
                        text.push(current);
                        index += 1;
                    }
                }
                if !closed {
                    return Err(CellError::Value);
                }
                tokens.push(Token::Text(text));
            }
            _ if ch.is_ascii_digit() || (ch == '.' && chars.get(index + 1).is_some_and(char::is_ascii_digit)) => {
                let start = index;
                let mut seen_dot = false;
                while index < chars.len() {
                    let current = chars[index];
                    if current.is_ascii_digit() {
                        index += 1;
                    } else if current == '.' && !seen_dot {
                        seen_dot = true;
                        index += 1;
                    } else {
                        break;
                    }
                }
                if matches!(chars.get(index), Some('e' | 'E')) {
                    let exponent_start = index;
                    index += 1;
                    if matches!(chars.get(index), Some('+' | '-')) {
                        index += 1;
                    }
                    let digits_start = index;
                    while chars.get(index).is_some_and(char::is_ascii_digit) {
                        index += 1;
                    }
                    if digits_start == index {
                        index = exponent_start;
                    }
                }
                let text: String = chars[start..index].iter().collect();
                let number = text.parse::<f64>().map_err(|_| CellError::Value)?;
                if !number.is_finite() {
                    return Err(CellError::Num);
                }
                tokens.push(Token::Number(number));
            }
            _ if ch.is_alphabetic() || ch == '_' || ch == '$' => {
                let start = index;
                while index < chars.len() {
                    let current = chars[index];
                    if current.is_alphanumeric() || current == '_' || current == '.' || current == '$' {
                        index += 1;
                    } else {
                        break;
                    }
                }
                let text: String = chars[start..index].iter().collect();
                tokens.push(Token::Ident(text));
            }
            _ => return Err(CellError::Name),
        }
    }
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    index: usize,
}

impl Parser {
    fn new(tokens: Vec<Token>) -> Self {
        Self { tokens, index: 0 }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.index)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.index).cloned();
        if token.is_some() {
            self.index += 1;
        }
        token
    }

    fn consume(&mut self, token: &Token) -> bool {
        if self.peek() == Some(token) {
            self.index += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, token: &Token) -> Result<(), CellError> {
        if self.consume(token) {
            Ok(())
        } else {
            Err(CellError::Value)
        }
    }

    fn parse(mut self) -> Result<Expr, CellError> {
        let expr = self.parse_comparison()?;
        if self.index < self.tokens.len() {
            return Err(CellError::Value);
        }
        Ok(expr)
    }

    fn parse_comparison(&mut self) -> Result<Expr, CellError> {
        let mut left = self.parse_concat()?;
        loop {
            let op = match self.peek() {
                Some(Token::Equal) => BinaryOp::Equal,
                Some(Token::NotEqual) => BinaryOp::NotEqual,
                Some(Token::Less) => BinaryOp::Less,
                Some(Token::LessEqual) => BinaryOp::LessEqual,
                Some(Token::Greater) => BinaryOp::Greater,
                Some(Token::GreaterEqual) => BinaryOp::GreaterEqual,
                _ => break,
            };
            self.index += 1;
            let right = self.parse_concat()?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_concat(&mut self) -> Result<Expr, CellError> {
        let mut left = self.parse_additive()?;
        while self.consume(&Token::Ampersand) {
            let right = self.parse_additive()?;
            left = Expr::Binary(BinaryOp::Concat, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_additive(&mut self) -> Result<Expr, CellError> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let op = match self.peek() {
                Some(Token::Plus) => BinaryOp::Add,
                Some(Token::Minus) => BinaryOp::Subtract,
                _ => break,
            };
            self.index += 1;
            let right = self.parse_multiplicative()?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> Result<Expr, CellError> {
        let mut left = self.parse_power()?;
        loop {
            let op = match self.peek() {
                Some(Token::Star) => BinaryOp::Multiply,
                Some(Token::Slash) => BinaryOp::Divide,
                _ => break,
            };
            self.index += 1;
            let right = self.parse_power()?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_power(&mut self) -> Result<Expr, CellError> {
        let left = self.parse_unary()?;
        if self.consume(&Token::Caret) {
            let right = self.parse_power()?;
            return Ok(Expr::Binary(BinaryOp::Power, Box::new(left), Box::new(right)));
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, CellError> {
        if self.consume(&Token::Plus) {
            let expr = self.parse_unary()?;
            return Ok(Expr::Unary(UnaryOp::Plus, Box::new(expr)));
        }
        if self.consume(&Token::Minus) {
            let expr = self.parse_unary()?;
            return Ok(Expr::Unary(UnaryOp::Minus, Box::new(expr)));
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Result<Expr, CellError> {
        let mut expr = self.parse_primary()?;
        while self.consume(&Token::Percent) {
            expr = Expr::Unary(UnaryOp::Percent, Box::new(expr));
        }
        Ok(expr)
    }

    fn parse_primary(&mut self) -> Result<Expr, CellError> {
        match self.next() {
            Some(Token::Number(number)) => Ok(Expr::Literal(Value::Number(number))),
            Some(Token::Text(text)) => Ok(Expr::Literal(Value::Text(text))),
            Some(Token::LeftParen) => {
                let expr = self.parse_comparison()?;
                self.expect(&Token::RightParen)?;
                Ok(expr)
            }
            Some(Token::Ident(name)) => {
                if self.consume(&Token::LeftParen) {
                    let mut args = Vec::new();
                    if !self.consume(&Token::RightParen) {
                        loop {
                            args.push(self.parse_comparison()?);
                            if self.consume(&Token::Comma) {
                                continue;
                            }
                            self.expect(&Token::RightParen)?;
                            break;
                        }
                    }
                    return Ok(Expr::Function(name.to_ascii_uppercase(), args));
                }
                if self.consume(&Token::Bang) {
                    let Some(Token::Ident(reference)) = self.next() else {
                        return Err(CellError::Ref);
                    };
                    let coord = parse_cell_ref(&reference).ok_or(CellError::Ref)?;
                    if coord.0 >= MAX_COLS || coord.1 >= MAX_ROWS {
                        return Err(CellError::Ref);
                    }
                    let start = CellRef {
                        sheet: Some(name),
                        coord,
                    };
                    return self.maybe_range(start);
                }
                if let Some(coord) = parse_cell_ref(&name) {
                    if coord.0 >= MAX_COLS || coord.1 >= MAX_ROWS {
                        return Err(CellError::Ref);
                    }
                    let start = CellRef {
                        sheet: None,
                        coord,
                    };
                    return self.maybe_range(start);
                }
                if name.eq_ignore_ascii_case("TRUE") {
                    return Ok(Expr::Literal(Value::Bool(true)));
                }
                if name.eq_ignore_ascii_case("FALSE") {
                    return Ok(Expr::Literal(Value::Bool(false)));
                }
                Ok(Expr::Name(name))
            }
            _ => Err(CellError::Value),
        }
    }

    fn maybe_range(&mut self, start: CellRef) -> Result<Expr, CellError> {
        if !self.consume(&Token::Colon) {
            return Ok(Expr::Ref(start));
        }
        let (sheet, coord) = match self.next() {
            Some(Token::Ident(reference)) => {
                let coord = parse_cell_ref(&reference).ok_or(CellError::Ref)?;
                (start.sheet.clone(), coord)
            }
            _ => return Err(CellError::Ref),
        };
        if coord.0 >= MAX_COLS || coord.1 >= MAX_ROWS {
            return Err(CellError::Ref);
        }
        Ok(Expr::Range(
            start,
            CellRef {
                sheet,
                coord,
            },
        ))
    }
}

struct Evaluator<'a> {
    workbook: &'a Workbook,
    cache: HashMap<(usize, CellCoord), Value>,
    stack: HashSet<(usize, CellCoord)>,
    depth: usize,
}

impl<'a> Evaluator<'a> {
    fn new(workbook: &'a Workbook) -> Self {
        Self {
            workbook,
            cache: HashMap::new(),
            stack: HashSet::new(),
            depth: 0,
        }
    }

    fn sheet_index(&self, name: &str) -> Option<usize> {
        self.workbook
            .sheets
            .iter()
            .position(|sheet| sheet.name.eq_ignore_ascii_case(name))
    }

    fn evaluate_cell(&mut self, sheet: usize, coord: CellCoord) -> Value {
        let key = (sheet, coord);
        if let Some(value) = self.cache.get(&key) {
            return value.clone();
        }
        if self.stack.contains(&key) || self.depth > 256 {
            return Value::Error(CellError::Cycle);
        }
        let Some(source) = self.workbook.sheets.get(sheet) else {
            return Value::Error(CellError::Ref);
        };
        let Some(cell) = source.cell(coord) else {
            return Value::Empty;
        };
        let formula = cell.formula.clone();
        let value = if let Some(formula) = formula {
            self.stack.insert(key);
            self.depth += 1;
            let parsed = Parser::new(tokenize(&formula).unwrap_or_default()).parse();
            let result = match parsed {
                Ok(expr) => self.evaluate_expr(sheet, &expr),
                Err(error) => Value::Error(error),
            };
            self.depth = self.depth.saturating_sub(1);
            self.stack.remove(&key);
            result
        } else {
            Value::from_cell(&Sheet::literal_value(&cell.input))
        };
        self.cache.insert(key, value.clone());
        value
    }

    fn evaluate_expr(&mut self, sheet: usize, expr: &Expr) -> Value {
        match expr {
            Expr::Literal(value) => value.clone(),
            Expr::Ref(reference) => {
                let Some(sheet_index) = self.resolve_sheet(reference, sheet) else {
                    return Value::Error(CellError::Ref);
                };
                self.evaluate_cell(sheet_index, reference.coord)
            }
            Expr::Range(start, end) => {
                let Some(sheet_index) = self.resolve_sheet(start, sheet) else {
                    return Value::Error(CellError::Ref);
                };
                if let Some(end_sheet) = &end.sheet
                    && self
                        .sheet_index(end_sheet)
                        .is_some_and(|index| index != sheet_index)
                {
                    return Value::Error(CellError::Ref);
                }
                self.range_values(sheet_index, start.coord, end.coord)
            }
            Expr::Name(name) => self.resolve_name(name),
            Expr::Unary(op, inner) => {
                let value = self.evaluate_expr(sheet, inner);
                match op {
                    UnaryOp::Plus => Value::Number(match value.number() {
                        Ok(number) => number,
                        Err(error) => return Value::Error(error),
                    }),
                    UnaryOp::Minus => Value::Number(match value.number() {
                        Ok(number) => -number,
                        Err(error) => return Value::Error(error),
                    }),
                    UnaryOp::Percent => Value::Number(match value.number() {
                        Ok(number) => number / 100.0,
                        Err(error) => return Value::Error(error),
                    }),
                }
            }
            Expr::Binary(op, left, right) => {
                let left = self.evaluate_expr(sheet, left);
                let right = self.evaluate_expr(sheet, right);
                self.binary(*op, left, right)
            }
            Expr::Function(name, args) => self.function(sheet, name, args),
        }
    }

    fn resolve_sheet(&self, reference: &CellRef, current: usize) -> Option<usize> {
        match &reference.sheet {
            Some(name) => self.sheet_index(name),
            None => Some(current),
        }
    }

    fn range_values(&mut self, sheet: usize, start: CellCoord, end: CellCoord) -> Value {
        let Some(source) = self.workbook.sheets.get(sheet) else {
            return Value::Error(CellError::Ref);
        };
        let min_col = start.0.min(end.0);
        let max_col = start.0.max(end.0);
        let min_row = start.1.min(end.1);
        let max_row = start.1.max(end.1);
        let mut coords: Vec<CellCoord> = source
            .cells
            .keys()
            .copied()
            .filter(|(col, row)| {
                *col >= min_col && *col <= max_col && *row >= min_row && *row <= max_row
            })
            .collect();
        coords.sort_by_key(|(col, row)| (*row, *col));
        let mut values = Vec::with_capacity(coords.len());
        for coord in coords.into_iter().take(100_000) {
            values.push(self.evaluate_cell(sheet, coord));
        }
        Value::Array(values)
    }

    fn resolve_name(&mut self, name: &str) -> Value {
        let Some(named) = self
            .workbook
            .named_ranges
            .iter()
            .find(|range| range.name.eq_ignore_ascii_case(name))
        else {
            return Value::Error(CellError::Name);
        };
        let range = named.clone();
        self.range_values(range.sheet, range.start, range.end)
    }

    fn binary(&self, op: BinaryOp, left: Value, right: Value) -> Value {
        match (op, &left, &right) {
            (BinaryOp::Concat, _, _) => {
                return Value::Text(format!("{}{}", left.display(), right.display()));
            }
            (BinaryOp::Equal, _, _) => {
                return self.compare(&left, &right).map(|order| Value::Bool(order == Ordering::Equal)).unwrap_or(Value::Error(CellError::Value));
            }
            (BinaryOp::NotEqual, _, _) => {
                return self.compare(&left, &right).map(|order| Value::Bool(order != Ordering::Equal)).unwrap_or(Value::Error(CellError::Value));
            }
            (BinaryOp::Less, _, _) => {
                return self.compare(&left, &right).map(|order| Value::Bool(order == Ordering::Less)).unwrap_or(Value::Error(CellError::Value));
            }
            (BinaryOp::LessEqual, _, _) => {
                return self.compare(&left, &right).map(|order| Value::Bool(order != Ordering::Greater)).unwrap_or(Value::Error(CellError::Value));
            }
            (BinaryOp::Greater, _, _) => {
                return self.compare(&left, &right).map(|order| Value::Bool(order == Ordering::Greater)).unwrap_or(Value::Error(CellError::Value));
            }
            (BinaryOp::GreaterEqual, _, _) => {
                return self.compare(&left, &right).map(|order| Value::Bool(order != Ordering::Less)).unwrap_or(Value::Error(CellError::Value));
            }
            _ => {}
        };
        let left_number = match left.number() {
            Ok(number) => number,
            Err(error) => return Value::Error(error),
        };
        let right_number = match right.number() {
            Ok(number) => number,
            Err(error) => return Value::Error(error),
        };
        let result = match op {
            BinaryOp::Add => left_number + right_number,
            BinaryOp::Subtract => left_number - right_number,
            BinaryOp::Multiply => left_number * right_number,
            BinaryOp::Divide => {
                if right_number.abs() < f64::EPSILON {
                    return Value::Error(CellError::DivZero);
                }
                left_number / right_number
            }
            BinaryOp::Power => left_number.powf(right_number),
            _ => return Value::Error(CellError::Value),
        };
        if result.is_nan() {
            Value::Error(CellError::Num)
        } else if result.is_infinite() {
            Value::Error(CellError::DivZero)
        } else {
            Value::Number(result)
        }
    }

    fn compare(&self, left: &Value, right: &Value) -> Option<Ordering> {
        let both_numeric = matches!(left, Value::Number(_) | Value::Bool(_) | Value::Empty)
            || matches!(right, Value::Number(_) | Value::Bool(_) | Value::Empty);
        if both_numeric
            && let (Ok(a), Ok(b)) = (left.number(), right.number())
        {
            return a.partial_cmp(&b);
        }
        match (left, right) {
            (Value::Text(a), Value::Text(b)) => Some(a.to_lowercase().cmp(&b.to_lowercase())),
            (Value::Error(error), _) | (_, Value::Error(error)) => {
                let _ = error;
                None
            }
            _ => Some(left.display().to_lowercase().cmp(&right.display().to_lowercase())),
        }
    }

    fn flattened(&mut self, sheet: usize, args: &[Expr]) -> Vec<Value> {
        let mut values = Vec::new();
        for arg in args {
            match self.evaluate_expr(sheet, arg) {
                Value::Array(items) => values.extend(items),
                value => values.push(value),
            }
        }
        values
    }

    fn function(&mut self, sheet: usize, name: &str, args: &[Expr]) -> Value {
        match name {
            "IF" => {
                if args.len() < 2 {
                    return Value::Error(CellError::Value);
                }
                let condition = self.evaluate_expr(sheet, &args[0]);
                let truthy = match condition.truthy() {
                    Ok(flag) => flag,
                    Err(error) => return Value::Error(error),
                };
                if truthy {
                    self.evaluate_expr(sheet, &args[1])
                } else if let Some(otherwise) = args.get(2) {
                    self.evaluate_expr(sheet, otherwise)
                } else {
                    Value::Bool(false)
                }
            }
            "IFERROR" => {
                if args.len() < 2 {
                    return Value::Error(CellError::Value);
                }
                let value = self.evaluate_expr(sheet, &args[0]);
                if matches!(value, Value::Error(_)) {
                    self.evaluate_expr(sheet, &args[1])
                } else {
                    value
                }
            }
            "SUM" | "PRODUCT" | "AVERAGE" | "MIN" | "MAX" | "COUNT" | "COUNTA" | "MEDIAN" => {
                let values = self.flattened(sheet, args);
                if let Some(error) = values.iter().find_map(|value| match value {
                    Value::Error(error) => Some(*error),
                    _ => None,
                }) {
                    return Value::Error(error);
                }
                let numbers: Vec<f64> = values.iter().filter_map(|value| value.number().ok()).collect();
                match name {
                    "SUM" => Value::Number(numbers.iter().sum()),
                    "PRODUCT" => {
                        if numbers.is_empty() {
                            Value::Number(0.0)
                        } else {
                            Value::Number(numbers.iter().product())
                        }
                    }
                    "AVERAGE" => {
                        if numbers.is_empty() {
                            Value::Error(CellError::DivZero)
                        } else {
                            Value::Number(numbers.iter().sum::<f64>() / numbers.len() as f64)
                        }
                    }
                    "MEDIAN" => {
                        if numbers.is_empty() {
                            Value::Error(CellError::Num)
                        } else {
                            let mut sorted = numbers;
                            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
                            let middle = sorted.len() / 2;
                            if sorted.len() % 2 == 0 {
                                Value::Number((sorted[middle - 1] + sorted[middle]) / 2.0)
                            } else {
                                Value::Number(sorted[middle])
                            }
                        }
                    }
                    "MIN" => Value::Number(
                        numbers
                            .iter()
                            .copied()
                            .reduce(f64::min)
                            .unwrap_or(0.0),
                    ),
                    "MAX" => Value::Number(
                        numbers
                            .iter()
                            .copied()
                            .reduce(f64::max)
                            .unwrap_or(0.0),
                    ),
                    "COUNT" => Value::Number(numbers.len() as f64),
                    "COUNTA" => Value::Number(
                        values
                            .iter()
                            .filter(|value| !matches!(value, Value::Empty))
                            .count() as f64,
                    ),
                    _ => Value::Error(CellError::Name),
                }
            }
            "AND" | "OR" => {
                let values = self.flattened(sheet, args);
                if values.is_empty() {
                    return Value::Error(CellError::Value);
                }
                let mut result = name == "AND";
                for value in &values {
                    let truthy = match value.truthy() {
                        Ok(flag) => flag,
                        Err(error) => return Value::Error(error),
                    };
                    if name == "AND" {
                        result = result && truthy;
                    } else {
                        result = result || truthy;
                    }
                }
                Value::Bool(result)
            }
            "NOT" => {
                if args.len() != 1 {
                    return Value::Error(CellError::Value);
                }
                match self.evaluate_expr(sheet, &args[0]).truthy() {
                    Ok(truthy) => Value::Bool(!truthy),
                    Err(error) => Value::Error(error),
                }
            }
            _ => {
                let values = self.flattened(sheet, args);
                if let Some(error) = values.iter().find_map(|value| match value {
                    Value::Error(error) => Some(*error),
                    _ => None,
                }) {
                    return Value::Error(error);
                }
                self.numeric_function(name, &values)
            }
        }
    }

    fn numeric_function(&self, name: &str, values: &[Value]) -> Value {
        let first = values.first().cloned().unwrap_or(Value::Empty);
        let second = values.get(1).cloned().unwrap_or(Value::Empty);
        let number = |value: &Value| value.number();
        let result = match name {
            "ABS" => number(&first).map(f64::abs),
            "SQRT" => number(&first).map(f64::sqrt),
            "EXP" => number(&first).map(f64::exp),
            "LN" => number(&first).map(f64::ln),
            "SIGN" => number(&first).map(f64::signum),
            "INT" => number(&first).map(f64::floor),
            "ROUND" => number(&first).and_then(|value| {
                let digits = number(&second).unwrap_or(0.0).clamp(-12.0, 12.0) as i32;
                let factor = 10f64.powi(digits);
                Ok((value * factor).round() / factor)
            }),
            "ROUNDUP" => number(&first).and_then(|value| {
                let digits = number(&second).unwrap_or(0.0).clamp(-12.0, 12.0) as i32;
                let factor = 10f64.powi(digits);
                Ok((value * factor).ceil() / factor)
            }),
            "ROUNDDOWN" => number(&first).and_then(|value| {
                let digits = number(&second).unwrap_or(0.0).clamp(-12.0, 12.0) as i32;
                let factor = 10f64.powi(digits);
                Ok((value * factor).floor() / factor)
            }),
            "POWER" => number(&first).and_then(|base| Ok(base.powf(number(&second)?))),
            "MOD" => number(&first).and_then(|value| {
                let divisor = number(&second)?;
                if divisor.abs() < f64::EPSILON {
                    Err(CellError::DivZero)
                } else {
                    Ok(value % divisor)
                }
            }),
            "PI" => Ok(std::f64::consts::PI),
            "LEN" => Ok(first.display().chars().count() as f64),
            "UPPER" => return Value::Text(first.display().to_uppercase()),
            "LOWER" => return Value::Text(first.display().to_lowercase()),
            "TRIM" => return Value::Text(first.display().split_whitespace().collect::<Vec<_>>().join(" ")),
            "CONCAT" | "CONCATENATE" => {
                return Value::Text(values.iter().map(Value::display).collect());
            }
            _ => return Value::Error(CellError::Name),
        };
        match result {
            Ok(number) if number.is_finite() => Value::Number(number),
            Ok(_) => Value::Error(CellError::Num),
            Err(error) => Value::Error(error),
        }
    }
}

/// Recalculate every cell in a workbook. Formula cells are evaluated with a
/// shared cache; literal cells are refreshed from their input text.
pub fn recalculate(workbook: &mut Workbook) {
    let keys: Vec<(usize, CellCoord, bool)> = workbook
        .sheets
        .iter()
        .enumerate()
        .flat_map(|(sheet_index, sheet)| {
            sheet
                .cells
                .iter()
                .map(move |(coord, cell)| (sheet_index, *coord, cell.is_formula()))
        })
        .collect();
    let results: Vec<((usize, CellCoord), CellValue)> = {
        let mut evaluator = Evaluator::new(workbook);
        keys.iter()
            .map(|(sheet, coord, formula)| {
                let value = if *formula {
                    evaluator.evaluate_cell(*sheet, *coord).to_cell()
                } else {
                    let input = workbook
                        .sheets
                        .get(*sheet)
                        .and_then(|source| source.cell(*coord))
                        .map(|cell| cell.input.as_str())
                        .unwrap_or_default();
                    CellValue::from(Sheet::literal_value(input))
                };
                ((*sheet, *coord), value)
            })
            .collect()
    };
    for ((sheet_index, coord), value) in results {
        if let Some(cell) = workbook
            .sheets
            .get_mut(sheet_index)
            .and_then(|sheet| sheet.cells.get_mut(&coord))
        {
            cell.value = value;
        }
    }
}

/// Evaluate a single expression against a sheet, primarily for tests and the
/// status bar. `source` must not include the leading `=`.
pub fn evaluate(workbook: &Workbook, sheet: usize, source: &str) -> CellValue {
    let mut evaluator = Evaluator::new(workbook);
    match Parser::new(tokenize(source).unwrap_or_default()).parse() {
        Ok(expr) => evaluator.evaluate_expr(sheet, &expr).to_cell(),
        Err(error) => CellValue::Error(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workbook_with(values: &[(CellCoord, &str)]) -> Workbook {
        let mut workbook = Workbook::blank();
        for (coord, input) in values {
            workbook.active_mut().set_input(*coord, *input);
        }
        recalculate(&mut workbook);
        workbook
    }

    #[test]
    fn sums_ranges_and_ignores_text() {
        let workbook = workbook_with(&[
            ((0, 0), "2"),
            ((0, 1), "3"),
            ((0, 2), "note"),
            ((1, 0), "=SUM(A1:A3)"),
        ]);
        assert_eq!(
            workbook.active().cell((1, 0)).map(|cell| cell.value.clone()),
            Some(CellValue::Number(5.0))
        );
    }

    #[test]
    fn detects_cycles() {
        let workbook = workbook_with(&[((0, 0), "=B1"), ((1, 0), "=A1")]);
        assert_eq!(
            workbook.active().cell((0, 0)).map(|cell| cell.value.clone()),
            Some(CellValue::Error(CellError::Cycle))
        );
    }

    #[test]
    fn conditional_and_arithmetic() {
        let workbook = workbook_with(&[
            ((0, 0), "10"),
            ((1, 0), "=IF(A1>=10, A1*2, 0)"),
            ((2, 0), "=ROUND(2.345, 2)"),
        ]);
        assert_eq!(
            workbook.active().cell((1, 0)).map(|cell| cell.value.clone()),
            Some(CellValue::Number(20.0))
        );
        assert_eq!(
            workbook.active().cell((2, 0)).map(|cell| cell.value.clone()),
            Some(CellValue::Number(2.35))
        );
    }

    #[test]
    fn division_by_zero_is_reported() {
        let workbook = workbook_with(&[((0, 0), "=1/0")]);
        assert_eq!(
            workbook.active().cell((0, 0)).map(|cell| cell.value.clone()),
            Some(CellValue::Error(CellError::DivZero))
        );
    }
}
