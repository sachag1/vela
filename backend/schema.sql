-- Vela accounts: what the sync service stores, and who may read it.
-- This is the whole server side. It runs on a Supabase project (Postgres).
--
-- One row per account, holding that account's spaces, pinned tabs and
-- settings. Browsing history, cookies and passwords are never sent.

create table if not exists public.sync (
  user_id uuid primary key default auth.uid() references auth.users (id) on delete cascade,
  data jsonb not null,
  device text not null default '',
  updated_at timestamptz not null default now(),
  constraint sync_size check (octet_length(data::text) < 400000),
  constraint sync_device check (char_length(device) < 80)
);

-- Row level security: an account only ever sees and writes its own row.
alter table public.sync enable row level security;

drop policy if exists "sync: read own row" on public.sync;
drop policy if exists "sync: add own row" on public.sync;
drop policy if exists "sync: change own row" on public.sync;
drop policy if exists "sync: delete own row" on public.sync;

create policy "sync: read own row" on public.sync
  for select to authenticated using ((select auth.uid()) = user_id);
create policy "sync: add own row" on public.sync
  for insert to authenticated with check ((select auth.uid()) = user_id);
create policy "sync: change own row" on public.sync
  for update to authenticated using ((select auth.uid()) = user_id) with check ((select auth.uid()) = user_id);
create policy "sync: delete own row" on public.sync
  for delete to authenticated using ((select auth.uid()) = user_id);

-- Nothing for visitors who are not signed in.
revoke all on public.sync from anon, authenticated;
grant select, insert, update, delete on public.sync to authenticated;

-- The server, not the client, dates each change.
create or replace function public.touch_sync() returns trigger
language plpgsql set search_path = '' as $$
begin
  new.updated_at := now();
  return new;
end $$;

drop trigger if exists sync_touch on public.sync;
create trigger sync_touch before insert or update on public.sync
  for each row execute function public.touch_sync();

-- "Delete my account": removes the account and, by cascade, its row.
create or replace function public.delete_account() returns void
language sql security definer set search_path = '' as $$
  delete from auth.users where id = (select auth.uid());
$$;

revoke all on function public.delete_account() from public, anon;
grant execute on function public.delete_account() to authenticated;
