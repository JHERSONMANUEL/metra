-- Unified indices leave with their values; the inputs, pie lines and pie templates that named
-- them keep no index, the monomials drop their codes (one left with none goes) and a month left
-- without values goes.
LET $codes = SELECT VALUE code FROM $ids;
UPDATE input SET iu = NONE WHERE iu IN $codes;
UPDATE project_footer SET iu = NONE WHERE iu IN $codes;
UPDATE project_monomial SET codes = array::complement(codes, $codes) WHERE codes CONTAINSANY $codes;
DELETE project_monomial WHERE array::len(codes) = 0;
UPDATE footer_template SET lines = array::map(lines, |$l| { position: $l.position, alias: $l.alias, name: $l.name, method: $l.method, value: $l.value, formula: $l.formula, highlight: $l.highlight, iu: IF $l.iu IN $codes { NONE } ELSE { $l.iu } }) WHERE lines.iu CONTAINSANY $codes;
DELETE unified_index_value WHERE code IN $codes;
LET $months = SELECT VALUE month FROM unified_index_value GROUP BY month;
DELETE unified_index_month WHERE month NOT IN $months;
DELETE $ids;
RETURN array::len($ids);
