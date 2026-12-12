-- Vela 0.8: sync everything. Purely additive and safe to run again.
-- Adds the documents (open tabs, bookmarks, extensions list) and the browsing
-- history of an account. `sync`, `devices` and `device_tabs` are not touched:
-- Vela 0.7 keeps working as before.

-- -------------------------------------------------------------- documents

create table if not exists public.documents (
  user_id uuid not null default auth.uid() references auth.users (id) on delete cascade,
  kind text not null,
  data jsonb not null,
  device text not null default '',
  updated_at timestamptz not null default clock_timestamp(),
  primary key (user_id, kind),
  constraint documents_kind check (kind in ('open', 'bookmarks', 'extensions', 'settings')),
  constraint documents_size check (octet_length(data::text) < 400000),
  constraint documents_device check (char_length(device) < 80)
);

-- A table made by an earlier run keeps the old list: set it again.
alter table public.documents drop constraint if exists documents_kind;
alter table public.documents add constraint documents_kind
  check (kind in ('open', 'bookmarks', 'extensions', 'settings'));

alter table public.documents enable row level security;

drop policy if exists "documents: read own rows" on public.documents;
drop policy if exists "documents: add own rows" on public.documents;
drop policy if exists "documents: change own rows" on public.documents;
drop policy if exists "documents: delete own rows" on public.documents;
drop policy if exists "documents: not from a removed device" on public.documents;

create policy "documents: read own rows" on public.documents
  for select to authenticated using ((select auth.uid()) = user_id);
create policy "documents: add own rows" on public.documents
  for insert to authenticated with check ((select auth.uid()) = user_id);
create policy "documents: change own rows" on public.documents
  for update to authenticated using ((select auth.uid()) = user_id) with check ((select auth.uid()) = user_id);
create policy "documents: delete own rows" on public.documents
  for delete to authenticated using ((select auth.uid()) = user_id);
create policy "documents: not from a removed device" on public.documents
  as restrictive for all to authenticated
  using (not public.session_revoked()) with check (not public.session_revoked());

revoke all on public.documents from anon, authenticated;
grant select, insert, update, delete on public.documents to authenticated;

-- The server, not the client, dates each change (the exact time: a reader
-- compares it to tell whether it has the latest version).
create or replace function public.touch_documents() returns trigger
language plpgsql set search_path = '' as $$
begin
  new.updated_at := clock_timestamp();
  return new;
end $$;

drop trigger if exists documents_touch on public.documents;
create trigger documents_touch before insert or update on public.documents
  for each row execute function public.touch_documents();

-- The signal says which document changed, never its content.
create or replace function public.announce_document() returns trigger
language plpgsql security definer set search_path = '' as $$
begin
  begin
    perform realtime.send(
      jsonb_build_object('what', 'doc', 'kind', new.kind, 'at', to_jsonb(new.updated_at), 'device', new.device),
      'change', 'vela:' || new.user_id::text, true);
  exception when others then
    -- A signal that cannot be sent never blocks the change itself.
    null;
  end;
  return null;
end $$;

drop trigger if exists documents_announce on public.documents;
create trigger documents_announce after insert or update on public.documents
  for each row execute function public.announce_document();

-- ---------------------------------------------------------------- history

create table if not exists public.history (
  user_id uuid not null default auth.uid() references auth.users (id) on delete cascade,
  url text not null,
  -- What the primary key looks at: urls can be long.
  url_key text generated always as (md5(url)) stored,
  title text not null default '',
  visits integer not null default 1,
  -- When the page was last visited, in seconds since 1970.
  last bigint not null default 0,
  device text not null default '',
  updated_at timestamptz not null default clock_timestamp(),
  primary key (user_id, url_key),
  constraint history_url check (char_length(url) < 2000),
  constraint history_title check (char_length(title) < 300),
  constraint history_device check (char_length(device) < 80)
);

create index if not exists history_user_updated on public.history (user_id, updated_at);
create index if not exists history_user_last on public.history (user_id, last desc);

-- When the history was last cleared: visits older than this are not taken back.
create table if not exists public.history_state (
  user_id uuid primary key default auth.uid() references auth.users (id) on delete cascade,
  cleared_at timestamptz
);

alter table public.history enable row level security;
alter table public.history_state enable row level security;

drop policy if exists "history: read own rows" on public.history;
drop policy if exists "history: not from a removed device" on public.history;
drop policy if exists "history_state: read own row" on public.history_state;
drop policy if exists "history_state: not from a removed device" on public.history_state;

-- Rows are read directly but only written through the functions below.
create policy "history: read own rows" on public.history
  for select to authenticated using ((select auth.uid()) = user_id);
create policy "history: not from a removed device" on public.history
  as restrictive for all to authenticated
  using (not public.session_revoked()) with check (not public.session_revoked());
create policy "history_state: read own row" on public.history_state
  for select to authenticated using ((select auth.uid()) = user_id);
create policy "history_state: not from a removed device" on public.history_state
  as restrictive for all to authenticated
  using (not public.session_revoked()) with check (not public.session_revoked());

revoke all on public.history from anon, authenticated;
revoke all on public.history_state from anon, authenticated;
grant select on public.history to authenticated;
grant select on public.history_state to authenticated;

-- Sends the history signal for the account: one per call, never the rows.
create or replace function public.announce_history(account uuid, device text) returns void
language plpgsql security definer set search_path = '' as $$
begin
  perform realtime.send(
    jsonb_build_object('what', 'history', 'device', device),
    'change', 'vela:' || account::text, true);
exception when others then
  null;
end $$;

revoke all on function public.announce_history(uuid, text) from public, anon, authenticated;

-- Adds or updates visits (at most 500 per call): the larger visit count and
-- the later date win. Visits older than the last "clear history" are ignored.
create or replace function public.push_history(rows jsonb, device text default '') returns integer
language plpgsql security definer set search_path = '' as $$
declare
  me uuid := (select auth.uid());
  cleared timestamptz;
  done integer;
begin
  if me is null or public.session_revoked() then
    raise exception 'not allowed';
  end if;
  if jsonb_typeof(rows) <> 'array' then
    return 0;
  end if;
  select cleared_at into cleared from public.history_state where user_id = me;

  -- Anything that is not an object, or has no usable address, is skipped. The
  -- numbers are read as numeric (a huge one never overflows) then clamped: a
  -- visit is never dated after the server's clock. (A NUL character cannot
  -- reach this function: jsonb refuses it before the call.)
  with incoming as (
    select left(u, 1999) as url,
           left(coalesce(t, ''), 299) as title,
           least(greatest(coalesce(v, 1), 1), 1000000)::integer as visits,
           least(greatest(coalesce(l, 0), 0), floor(extract(epoch from now())))::bigint as last
    from (
      select case when jsonb_typeof(e -> 'url') = 'string' then e ->> 'url' end as u,
             case when jsonb_typeof(e -> 'title') = 'string' then e ->> 'title' end as t,
             case when jsonb_typeof(e -> 'visits') = 'number' then (e ->> 'visits')::numeric end as v,
             case when jsonb_typeof(e -> 'last') = 'number' then (e ->> 'last')::numeric end as l
      from (select e from jsonb_array_elements(rows) as e where jsonb_typeof(e) = 'object' limit 500) as capped
    ) as r
    where u is not null and u <> '' and char_length(u) < 2000
      and (cleared is null or coalesce(l, 0) >= extract(epoch from cleared))
  ), merged as (
    -- Two rows for one address in the same call: keep the best of them.
    select url, max(title) filter (where title <> '') as title, max(visits) as visits, max(last) as last
    from incoming group by url
  )
  insert into public.history as h (user_id, url, title, visits, last, device, updated_at)
  select me, url, coalesce(title, ''), visits, last, left(coalesce(device, ''), 79), clock_timestamp()
  from merged
  -- Always in the same order, so that two calls at once cannot lock each other.
  order by url collate "C"
  on conflict (user_id, url_key) do update
    set visits = greatest(h.visits, excluded.visits),
        last = greatest(h.last, excluded.last),
        title = case when excluded.title <> '' then excluded.title else h.title end,
        device = excluded.device,
        updated_at = clock_timestamp();
  get diagnostics done = row_count;

  -- Only the 5000 most recent addresses of the account are kept.
  delete from public.history
  where user_id = me and url_key in (
    select url_key from public.history where user_id = me
    order by last desc, url_key offset 5000
  );

  if done > 0 then
    perform public.announce_history(me, left(coalesce(device, ''), 79));
  end if;
  return done;
end $$;

-- "Clear history": deletes the account's history up to the moment of the click
-- (clamped to now: a delayed call must not erase what other devices visited
-- after the click) and remembers when, so that the other devices clear what
-- they hold from before. Without a click time, it is now.
drop function if exists public.clear_history(text);
create or replace function public.clear_history(device text default '', clicked_at timestamptz default null) returns timestamptz
language plpgsql security definer set search_path = '' as $$
declare
  me uuid := (select auth.uid());
  moment timestamptz := least(coalesce(clicked_at, clock_timestamp()), clock_timestamp());
begin
  if me is null or public.session_revoked() then
    raise exception 'not allowed';
  end if;
  delete from public.history where user_id = me and last <= floor(extract(epoch from moment));
  insert into public.history_state (user_id, cleared_at) values (me, moment)
  on conflict (user_id) do update set cleared_at = greatest(public.history_state.cleared_at, excluded.cleared_at);
  perform public.announce_history(me, left(coalesce(device, ''), 79));
  return (select cleared_at from public.history_state where user_id = me);
end $$;

revoke all on function public.push_history(jsonb, text) from public, anon;
revoke all on function public.clear_history(text, timestamptz) from public, anon;
grant execute on function public.push_history(jsonb, text) to authenticated;
grant execute on function public.clear_history(text, timestamptz) to authenticated;
