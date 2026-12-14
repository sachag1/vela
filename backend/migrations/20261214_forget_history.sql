-- Vela 0.9: remove a page (or a period) from the history of an account.
-- Additive and safe to run again. Vela 0.8.2 keeps working as before: a mark
-- is an ordinary row (empty title, one visit, date 0) that it reads and
-- ignores, and it never revives a page with a visit older than the mark.

-- A forgotten page stays in the table as a "mark" for 90 days, so that the
-- other computers remove it at their next pull. `updated_at` moves with it:
-- the pull cursor of every device sees it.
alter table public.history add column if not exists forgotten_at timestamptz;

create index if not exists history_user_forgotten on public.history (user_id, forgotten_at)
  where forgotten_at is not null;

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

-- Same function as before, with two changes: a visit older than the mark of
-- a forgotten page is ignored (a newer one brings the page back), and the cap
-- of 5000 addresses does not count the marks.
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

revoke all on function public.forget_history(text[], text, timestamptz) from public, anon;
revoke all on function public.push_history(jsonb, text) from public, anon;
grant execute on function public.forget_history(text[], text, timestamptz) to authenticated;
grant execute on function public.push_history(jsonb, text) to authenticated;
