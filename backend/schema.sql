-- Vela accounts: what the sync service stores, and who may read it.
-- This is the whole server side. It runs on a Supabase project (Postgres).
-- An existing project is brought up to date with the files in migrations/.
--
-- `sync`: one row per account, holding that account's spaces, pinned tabs
-- and settings. `devices` and `device_tabs` (further down): the computers of
-- an account and the tabs each has open. `documents` and `history` (at the
-- end): the open tabs, bookmarks, extensions list and browsing history, each
-- of which the user can switch off. None of it is end-to-end encrypted: it is
-- protected per account and in transit. Passwords, cookies and page content
-- are never sent.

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

-- =====================================================================
-- Live sync (same statements as migrations/20261211_realtime_sync.sql):
-- the devices of an account, the tabs each one has open, and the signal
-- that tells the other devices that something changed. A private window
-- never writes here; page content is never sent.
-- =====================================================================

-- ---------------------------------------------------------------- devices

create table if not exists public.devices (
  id uuid primary key,
  user_id uuid not null default auth.uid() references auth.users (id) on delete cascade,
  name text not null default '',
  platform text not null default '',
  -- The sign-in session this device uses: what "remove this device" closes.
  session_id uuid,
  created_at timestamptz not null default now(),
  last_seen timestamptz not null default now(),
  -- Set when another device removed this one. The row stays for a while so
  -- that the removed device learns it, then it is purged.
  revoked_at timestamptz,
  constraint devices_name check (char_length(name) <= 80),
  constraint devices_platform check (char_length(platform) <= 40)
);

create index if not exists devices_user on public.devices (user_id);
create index if not exists devices_session on public.devices (session_id);

-- ------------------------------------------------------------ device_tabs

create table if not exists public.device_tabs (
  device_id uuid primary key references public.devices (id) on delete cascade,
  user_id uuid not null default auth.uid() references auth.users (id) on delete cascade,
  data jsonb not null,
  -- Counted by the device itself: a reader never goes back to an older one.
  rev bigint not null default 0,
  updated_at timestamptz not null default now(),
  constraint device_tabs_size check (octet_length(data::text) < 400000)
);

create index if not exists device_tabs_user on public.device_tabs (user_id);

-- --------------------------------------------------------------- sessions

-- The sign-in session of the caller, read from its token.
create or replace function public.current_session() returns uuid
language sql stable set search_path = '' as $$
  select nullif((select auth.jwt()) ->> 'session_id', '')::uuid;
$$;

-- True when the caller's session belongs to a device that was removed. Its
-- token may stay valid for up to an hour: this is what locks it out at once.
create or replace function public.session_revoked() returns boolean
language sql stable security definer set search_path = '' as $$
  select exists (
    select 1 from public.devices
    where session_id = public.current_session() and revoked_at is not null
  );
$$;

revoke all on function public.current_session() from public, anon;
revoke all on function public.session_revoked() from public, anon;
grant execute on function public.current_session() to authenticated;
grant execute on function public.session_revoked() to authenticated;

-- --------------------------------------------------- row level security

alter table public.devices enable row level security;
alter table public.device_tabs enable row level security;

drop policy if exists "devices: read own rows" on public.devices;
drop policy if exists "devices: not from a removed device" on public.devices;
drop policy if exists "device_tabs: read own rows" on public.device_tabs;
drop policy if exists "device_tabs: add own device" on public.device_tabs;
drop policy if exists "device_tabs: change own device" on public.device_tabs;
drop policy if exists "device_tabs: delete own device" on public.device_tabs;
drop policy if exists "device_tabs: not from a removed device" on public.device_tabs;
drop policy if exists "sync: not from a removed device" on public.sync;

-- Devices are read directly, but only written through the functions below.
create policy "devices: read own rows" on public.devices
  for select to authenticated using ((select auth.uid()) = user_id);

-- An account reads the tabs of all its devices; a device only writes its own
-- row, from the session it registered with.
create policy "device_tabs: read own rows" on public.device_tabs
  for select to authenticated using ((select auth.uid()) = user_id);
create policy "device_tabs: add own device" on public.device_tabs
  for insert to authenticated with check (
    (select auth.uid()) = user_id
    and exists (
      select 1 from public.devices d
      where d.id = device_id and d.user_id = (select auth.uid())
        and d.revoked_at is null and d.session_id = public.current_session()
    )
  );
create policy "device_tabs: change own device" on public.device_tabs
  for update to authenticated
  using ((select auth.uid()) = user_id)
  with check (
    (select auth.uid()) = user_id
    and exists (
      select 1 from public.devices d
      where d.id = device_id and d.user_id = (select auth.uid())
        and d.revoked_at is null and d.session_id = public.current_session()
    )
  );
create policy "device_tabs: delete own device" on public.device_tabs
  for delete to authenticated using (
    (select auth.uid()) = user_id
    and exists (
      select 1 from public.devices d
      where d.id = device_id and d.session_id = public.current_session()
    )
  );

-- A removed device reads and writes nothing more, whatever its token says.
create policy "devices: not from a removed device" on public.devices
  as restrictive for all to authenticated
  using (not public.session_revoked()) with check (not public.session_revoked());
create policy "device_tabs: not from a removed device" on public.device_tabs
  as restrictive for all to authenticated
  using (not public.session_revoked()) with check (not public.session_revoked());
create policy "sync: not from a removed device" on public.sync
  as restrictive for all to authenticated
  using (not public.session_revoked()) with check (not public.session_revoked());

revoke all on public.devices from anon, authenticated;
revoke all on public.device_tabs from anon, authenticated;
grant select on public.devices to authenticated;
grant select, insert, update, delete on public.device_tabs to authenticated;

-- The server dates each change.
create or replace function public.touch_device_tabs() returns trigger
language plpgsql set search_path = '' as $$
begin
  new.updated_at := now();
  return new;
end $$;

drop trigger if exists device_tabs_touch on public.device_tabs;
create trigger device_tabs_touch before insert or update on public.device_tabs
  for each row execute function public.touch_device_tabs();

-- ------------------------------------------------------ device functions

-- Called by a device when it starts syncing, then every few minutes: adds it
-- to the account or says it is still there. Fails with "device revoked" once
-- the device has been removed from another one.
create or replace function public.register_device(device uuid, device_name text, device_platform text default 'windows')
returns public.devices
language plpgsql security definer set search_path = '' as $$
declare
  me uuid := (select auth.uid());
  found public.devices;
begin
  if me is null then
    raise exception 'not signed in';
  end if;
  if public.session_revoked() then
    raise exception 'device revoked';
  end if;

  -- Removed devices are forgotten after thirty days.
  delete from public.devices
  where user_id = me and revoked_at is not null and revoked_at < now() - interval '30 days';

  select * into found from public.devices where id = device;
  if found.id is not null then
    if found.user_id <> me then
      raise exception 'device belongs to another account';
    end if;
    if found.revoked_at is not null then
      raise exception 'device revoked';
    end if;
    update public.devices
    set name = left(coalesce(device_name, ''), 80),
        platform = left(coalesce(device_platform, ''), 40),
        session_id = public.current_session(),
        last_seen = now()
    where id = device
    returning * into found;
    return found;
  end if;

  if (select count(*) from public.devices where user_id = me and revoked_at is null) >= 20 then
    raise exception 'too many devices';
  end if;
  insert into public.devices (id, user_id, name, platform, session_id)
  values (device, me, left(coalesce(device_name, ''), 80), left(coalesce(device_platform, ''), 40), public.current_session())
  returning * into found;
  return found;
end $$;

-- "Remove this device", asked from another device of the account: its open
-- tabs are deleted, it is locked out at once, and its session is closed so
-- that it cannot renew its token.
create or replace function public.revoke_device(device uuid) returns void
language plpgsql security definer set search_path = '' as $$
declare
  me uuid := (select auth.uid());
  closed uuid;
begin
  if me is null or public.session_revoked() then
    raise exception 'not allowed';
  end if;
  update public.devices set revoked_at = now()
  where id = device and user_id = me and revoked_at is null
  returning session_id into closed;
  if not found then
    return;
  end if;
  delete from public.device_tabs where device_id = device;
  if closed is not null then
    begin
      delete from auth.sessions where id = closed and user_id = me;
    exception when others then
      -- Without the right to close the session, the lock above still holds.
      null;
    end;
  end if;
end $$;

-- A device leaving on its own (signing out): its row and its tabs go.
create or replace function public.leave_device(device uuid) returns void
language sql security definer set search_path = '' as $$
  delete from public.devices
  where id = device and user_id = (select auth.uid()) and session_id = public.current_session();
$$;

revoke all on function public.register_device(uuid, text, text) from public, anon;
revoke all on function public.revoke_device(uuid) from public, anon;
revoke all on function public.leave_device(uuid) from public, anon;
grant execute on function public.register_device(uuid, text, text) to authenticated;
grant execute on function public.revoke_device(uuid) to authenticated;
grant execute on function public.leave_device(uuid) to authenticated;

-- --------------------------------------------------------------- realtime

-- Each change is announced on the account's private channel, "vela:<user>".
-- The message says what changed, never the data itself: devices then read
-- the rows through the policies above.
create or replace function public.announce_change() returns trigger
language plpgsql security definer set search_path = '' as $$
declare
  account uuid;
  message jsonb;
begin
  if tg_table_name = 'sync' then
    account := new.user_id;
    message := jsonb_build_object('what', 'shared', 'at', to_jsonb(new.updated_at));
  elsif tg_table_name = 'device_tabs' then
    if tg_op = 'DELETE' then
      account := old.user_id;
      message := jsonb_build_object('what', 'tabs', 'device', old.device_id, 'gone', true);
    else
      account := new.user_id;
      message := jsonb_build_object('what', 'tabs', 'device', new.device_id, 'rev', new.rev);
    end if;
  else
    if tg_op = 'DELETE' then
      account := old.user_id;
      message := jsonb_build_object('what', 'devices', 'device', old.id);
    else
      -- "Still there" every few minutes is not news.
      if tg_op = 'UPDATE' and new.name = old.name and new.revoked_at is not distinct from old.revoked_at then
        return null;
      end if;
      account := new.user_id;
      message := jsonb_build_object('what', 'devices', 'device', new.id);
    end if;
  end if;
  begin
    perform realtime.send(message, 'change', 'vela:' || account::text, true);
  exception when others then
    -- A signal that cannot be sent never blocks the change itself.
    null;
  end;
  return null;
end $$;

drop trigger if exists sync_announce on public.sync;
create trigger sync_announce after insert or update on public.sync
  for each row execute function public.announce_change();
drop trigger if exists device_tabs_announce on public.device_tabs;
create trigger device_tabs_announce after insert or update or delete on public.device_tabs
  for each row execute function public.announce_change();
drop trigger if exists devices_announce on public.devices;
create trigger devices_announce after insert or update or delete on public.devices
  for each row execute function public.announce_change();

-- Who may listen: an account, to its own channel only. No policy lets a
-- client send on it: only the triggers above do.
drop policy if exists "vela: listen to own account" on realtime.messages;
create policy "vela: listen to own account" on realtime.messages
  for select to authenticated using (
    realtime.messages.extension = 'broadcast'
    and (select realtime.topic()) = 'vela:' || (select auth.uid())::text
    and not public.session_revoked()
  );

-- =====================================================================
-- Sync everything (same statements as migrations/20261212_sync_all.sql):
-- open tabs, bookmarks and the extensions list as documents, and the browsing
-- history. Passwords, cookies and page content are never sent.
-- =====================================================================

-- -------------------------------------------------------------- documents

create table if not exists public.documents (
  user_id uuid not null default auth.uid() references auth.users (id) on delete cascade,
  kind text not null,
  data jsonb not null,
  device text not null default '',
  updated_at timestamptz not null default clock_timestamp(),
  primary key (user_id, kind),
  constraint documents_kind check (kind in ('open', 'bookmarks', 'extensions', 'settings', 'folders')),
  constraint documents_size check (octet_length(data::text) < 400000),
  constraint documents_device check (char_length(device) < 80)
);

-- A table made by an earlier run keeps the old list: set it again.
alter table public.documents drop constraint if exists documents_kind;
alter table public.documents add constraint documents_kind
  check (kind in ('open', 'bookmarks', 'extensions', 'settings', 'folders'));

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
  -- A forgotten page stays as a "mark" for 90 days, so that the other
  -- computers remove it at their next pull.
  forgotten_at timestamptz,
  primary key (user_id, url_key),
  constraint history_url check (char_length(url) < 2000),
  constraint history_title check (char_length(title) < 300),
  constraint history_device check (char_length(device) < 80)
);

create index if not exists history_user_updated on public.history (user_id, updated_at);
create index if not exists history_user_last on public.history (user_id, last desc);
create index if not exists history_user_forgotten on public.history (user_id, forgotten_at)
  where forgotten_at is not null;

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
-- the later date win. Visits older than the last "clear history", or than the
-- mark of a forgotten page, are ignored (a newer one brings the page back).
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
    set visits = case when h.forgotten_at is not null then excluded.visits else greatest(h.visits, excluded.visits) end,
        last = case when h.forgotten_at is not null then excluded.last else greatest(h.last, excluded.last) end,
        title = case when excluded.title <> '' then excluded.title when h.forgotten_at is not null then '' else h.title end,
        device = excluded.device,
        forgotten_at = null,
        updated_at = clock_timestamp()
    -- (a visit older than the mark does not bring the page back)
    where h.forgotten_at is null or excluded.last > floor(extract(epoch from h.forgotten_at));
  get diagnostics done = row_count;

  -- Only the 5000 most recent addresses of the account are kept (the marks
  -- are not addresses: they leave after 90 days).
  delete from public.history
  where user_id = me and url_key in (
    select url_key from public.history where user_id = me and forgotten_at is null
    order by last desc, url_key offset 5000
  );
  delete from public.history
  where user_id = me and forgotten_at is not null
    and forgotten_at < clock_timestamp() - interval '90 days';

  if done > 0 then
    perform public.announce_history(me, left(coalesce(device, ''), 79));
  end if;
  return done;
end $$;

-- Forgets pages (at most 500 per call). `clicked_at` is the moment of the
-- click, clamped to now. A visit that another device made after that moment
-- is kept. Calling it again with the same pages changes nothing more.
create or replace function public.forget_history(urls text[], device text default '', clicked_at timestamptz default null) returns integer
language plpgsql security definer set search_path = '' as $$
declare
  me uuid := (select auth.uid());
  moment timestamptz := least(coalesce(clicked_at, clock_timestamp()), clock_timestamp());
  done integer;
begin
  if me is null or public.session_revoked() then
    raise exception 'not allowed';
  end if;
  if urls is null or cardinality(urls) = 0 then
    return 0;
  end if;
  if cardinality(urls) > 500 then
    raise exception 'too many addresses';
  end if;

  insert into public.history as h (user_id, url, title, visits, last, device, updated_at, forgotten_at)
  select me, u, '', 1, 0, left(coalesce(device, ''), 79), clock_timestamp(), moment
  from unnest(urls) as u
  where u is not null and u <> '' and char_length(u) < 2000
  group by u
  -- Always in the same order, so that two calls at once cannot lock each other.
  order by u collate "C"
  on conflict (user_id, url_key) do update
    set title = '',
        visits = 1,
        last = 0,
        device = excluded.device,
        forgotten_at = greatest(coalesce(h.forgotten_at, excluded.forgotten_at), excluded.forgotten_at),
        updated_at = clock_timestamp()
    -- (a visit made elsewhere after the click stays)
    where h.last <= floor(extract(epoch from excluded.forgotten_at));
  get diagnostics done = row_count;

  -- Marks older than 90 days are of no use any more.
  delete from public.history
  where user_id = me and forgotten_at is not null
    and forgotten_at < clock_timestamp() - interval '90 days';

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
revoke all on function public.forget_history(text[], text, timestamptz) from public, anon;
revoke all on function public.clear_history(text, timestamptz) from public, anon;
grant execute on function public.push_history(jsonb, text) to authenticated;
grant execute on function public.forget_history(text[], text, timestamptz) to authenticated;
grant execute on function public.clear_history(text, timestamptz) to authenticated;
