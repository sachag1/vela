-- Vela 0.9: the folders of the bookmarks travel with the account, in a fifth
-- document. Additive and safe to run again: older versions ignore this kind.
alter table public.documents drop constraint if exists documents_kind;
alter table public.documents add constraint documents_kind
  check (kind in ('open', 'bookmarks', 'extensions', 'settings', 'folders'));
