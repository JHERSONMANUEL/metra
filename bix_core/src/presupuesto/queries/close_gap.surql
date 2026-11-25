-- No gap where a row left (`$gap`: its code, or NONE; set by the query this follows, delete_item or
-- save_item): its later siblings, and everything inside them, move one place up, in one statement
-- over one index range: from its code to the end of the title that held it ("01.04" stops before
-- "01/"; "a" closes the first level). Every row there shares the prefix before its two digits
-- ("01." for "01.04"), and those digits less one, kept two wide (99 + n is 100 + the new number,
-- read past its first digit), are its new ones. The range is read in code order, so each row takes a code already freed. A row parked
-- at 00 (save_item) sorts before it and stays. The WHERE reads only top-level LETs (query_lint.rs).
LET $gap_cut = IF $gap = NONE { 0 } ELSE { string::len($gap) - 2 };
LET $gap_prefix = string::slice($gap ?? "", 0, $gap_cut);
LET $gap_end = IF $gap = NONE {
  NONE
} ELSE IF $gap_cut = 0 {
  "a"
} ELSE {
  string::concat(string::slice($gap, 0, $gap_cut - 1), "/")
};
IF $gap != NONE {
  UPDATE project_item SET code = string::concat(
    $gap_prefix,
    string::slice(<string> (99 + <int> string::slice(code, $gap_cut, $gap_cut + 2)), 1),
    string::slice(code, $gap_cut + 2)
  )
  WHERE project = $project AND code > $gap AND code < $gap_end;
};
