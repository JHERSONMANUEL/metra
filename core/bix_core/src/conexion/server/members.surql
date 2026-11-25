-- Users who see or edit only some projects (BIX's project users, RECORD access `bix_member`).
-- Applied when an Owner saves the first one, never by «Preparar»: it replaces the table
-- permissions an administrator may have given by hand. System users (Root, Namespace,
-- Database) skip table permissions and keep seeing everything. A table added to the schema
-- later needs its line here, or project users cannot reach it.
DEFINE TABLE IF NOT EXISTS bix_member SCHEMAFULL PERMISSIONS FOR select WHERE id = $auth.id;
DEFINE FIELD IF NOT EXISTS name ON bix_member TYPE string;
DEFINE FIELD IF NOT EXISTS pass ON bix_member TYPE string PERMISSIONS FOR select NONE;
-- Projects it sees; the ones it edits are among them.
DEFINE FIELD IF NOT EXISTS sees ON bix_member TYPE array<record<projects>> DEFAULT [];
DEFINE FIELD IF NOT EXISTS edits ON bix_member TYPE array<record<projects>> DEFAULT [];
DEFINE INDEX IF NOT EXISTS idx_bix_member_name ON bix_member FIELDS name UNIQUE;
DEFINE ACCESS OVERWRITE bix_member ON DATABASE TYPE RECORD
  SIGNIN (SELECT * FROM bix_member WHERE name = $name AND crypto::argon2::compare(pass, $pass))
  DURATION FOR TOKEN 1h, FOR SESSION 12h;

-- Projects: seen or edited as listed; created and deleted only by system users.
ALTER TABLE projects PERMISSIONS
  FOR select WHERE id IN $auth.sees
  FOR update WHERE id IN $auth.edits
  FOR create, delete NONE;
-- What a project holds follows its project.
ALTER TABLE project_item PERMISSIONS FOR select WHERE project IN $auth.sees FOR create, update, delete WHERE project IN $auth.edits;
ALTER TABLE project_input PERMISSIONS FOR select WHERE project IN $auth.sees FOR create, update, delete WHERE project IN $auth.edits;
ALTER TABLE project_overhead PERMISSIONS FOR select WHERE project IN $auth.sees FOR create, update, delete WHERE project IN $auth.edits;
ALTER TABLE project_footer PERMISSIONS FOR select WHERE project IN $auth.sees FOR create, update, delete WHERE project IN $auth.edits;
ALTER TABLE project_sub PERMISSIONS FOR select WHERE project IN $auth.sees FOR create, update, delete WHERE project IN $auth.edits;
ALTER TABLE ai_message PERMISSIONS FOR select WHERE project IN $auth.sees FOR create, update, delete WHERE project IN $auth.edits;
ALTER TABLE project_monomial PERMISSIONS FOR select WHERE project IN $auth.sees FOR create, update, delete WHERE project IN $auth.edits;
ALTER TABLE project_task PERMISSIONS FOR select WHERE project IN $auth.sees FOR create, update, delete WHERE project IN $auth.edits;
ALTER TABLE project_acu PERMISSIONS FOR select WHERE in.project IN $auth.sees FOR create, update, delete WHERE in.project IN $auth.edits;
-- Shared catalogs: everyone reads them; whoever edits a project adds to them. Deleting is left
-- to system users: a project user cannot see whether another project still uses an entry, so
-- the cleanup after a delete skips it (an unused name stays, harmless).
ALTER TABLE unit PERMISSIONS FOR select FULL FOR create, update WHERE array::len($auth.edits) > 0 FOR delete NONE;
ALTER TABLE input_type PERMISSIONS FOR select FULL FOR create, update WHERE array::len($auth.edits) > 0 FOR delete NONE;
ALTER TABLE item PERMISSIONS FOR select FULL FOR create, update WHERE array::len($auth.edits) > 0 FOR delete NONE;
ALTER TABLE input PERMISSIONS FOR select FULL FOR create, update WHERE array::len($auth.edits) > 0 FOR delete NONE;
ALTER TABLE footer_template PERMISSIONS FOR select FULL FOR create, update WHERE array::len($auth.edits) > 0 FOR delete NONE;
ALTER TABLE overhead_template PERMISSIONS FOR select FULL FOR create, update WHERE array::len($auth.edits) > 0 FOR delete NONE;
ALTER TABLE steel_bar PERMISSIONS FOR select FULL FOR create, update WHERE array::len($auth.edits) > 0 FOR delete NONE;
ALTER TABLE unified_index PERMISSIONS FOR select FULL FOR create, update WHERE array::len($auth.edits) > 0 FOR delete NONE;
ALTER TABLE unified_index_value PERMISSIONS FOR select FULL FOR create, update WHERE array::len($auth.edits) > 0 FOR delete NONE;
ALTER TABLE unified_index_month PERMISSIONS FOR select FULL FOR create, update WHERE array::len($auth.edits) > 0 FOR delete NONE;
