-- Friday's encrypted copy, for Supabase (script 1). Paste all of it into the SQL Editor of a project
-- that's only for this, and press Run. Running it again is harmless: it keeps the copy, and sets the
-- password of the role. What each part is for: docs/decisions/0047-an-encrypted-copy-in-supabase.md.
begin;

-- The role that Friday signs in as. It can run the functions below and nothing else. This is a SCRAM
-- verifier, which tells whether a password is right, and not the password itself.
do $$
begin
    if not exists (select from pg_catalog.pg_roles where rolname = 'friday_copy') then
        create role friday_copy;
    end if;
end
$$;
alter role friday_copy with login noinherit connection limit 10 password '{VERIFIER}';
alter role friday_copy set statement_timeout = '60s';
alter role friday_copy set idle_in_transaction_session_timeout = '5min';

-- A schema of its own, which Supabase's API doesn't offer.
create schema if not exists friday;

-- Who may write. Each takeover adds one to the epoch. One row.
create table if not exists friday.owner (
    one     boolean primary key default true check (one),
    epoch   bigint not null default 0,
    writer  uuid,                       -- the computer, under a random name
    since   timestamptz,
    before  uuid,                       -- the token of the last batch before it took over
    current uuid                        -- the copy that counts, once it's whole
);
insert into friday.owner (one) values (true) on conflict do nothing;

create table if not exists friday.copies (
    id          uuid primary key,
    number      bigint not null default 0,  -- of the last batch
    token       uuid not null,              -- and its random id
    wrapped_key bytea not null,             -- encrypted with the passphrase
    head        bytea,                      -- encrypted: what the copy says about itself
    sent_at     timestamptz
);

create table if not exists friday.records (
    copy   uuid not null references friday.copies (id) on delete cascade,
    name   bytea not null,                  -- an HMAC, so it doesn't say what it is
    number bigint not null,                 -- of the batch that it was last sent in
    sealed bytea not null,                  -- encrypted
    primary key (copy, name)
);
-- It looks like random bytes, so trying to make it smaller is a waste.
alter table friday.records alter column sealed set storage external;

-- On, with no policy: whoever isn't the owner of the tables sees no rows, even if somebody gave them
-- rights by mistake.
alter table friday.owner enable row level security;
alter table friday.copies enable row level security;
alter table friday.records enable row level security;

-- Every write goes through this. It holds the row until the write is done, so two computers can't both
-- pass.
create or replace function friday.expect_writer(the_epoch bigint, the_writer uuid) returns void
language plpgsql security definer set search_path = pg_catalog, pg_temp as $$
declare
    held friday.owner;
begin
    select * into strict held from friday.owner for update;
    if held.epoch <> the_epoch or held.writer is distinct from the_writer then
        raise exception 'another computer has taken over' using errcode = 'ZF001';
    end if;
end
$$;

-- Everything but the records. One row for each copy, or one without a copy.
create or replace function friday.look() returns table (
    script integer, epoch bigint, writer uuid, since timestamptz, before uuid, current uuid, bytes bigint,
    copy uuid, number bigint, token uuid, wrapped_key bytea, head bytea, sent_at timestamptz
)
language sql stable security definer set search_path = pg_catalog, pg_temp as $$
    select 1, o.epoch, o.writer, o.since, o.before, o.current, pg_database_size(current_database()),
        c.id, c.number, c.token, c.wrapped_key, c.head, c.sent_at
    from friday.owner o left join friday.copies c on true
$$;

-- Makes `new_writer` the one who writes, if nothing has happened since `seen_token`. Returns the epoch.
create or replace function friday.take_over(seen_epoch bigint, seen_token uuid, new_writer uuid) returns bigint
language plpgsql security definer set search_path = pg_catalog, pg_temp as $$
declare
    held friday.owner;
    last uuid;
begin
    select * into strict held from friday.owner for update;
    if held.writer = new_writer then
        return held.epoch;  -- it worked before, and the answer was lost
    end if;
    select c.token into last from friday.copies c where c.id = held.current;
    if held.epoch <> seen_epoch or last is distinct from seen_token then
        raise exception 'the copy has changed since you looked' using errcode = 'ZF002';
    end if;
    update friday.owner set epoch = held.epoch + 1, writer = new_writer, since = now(), before = last;
    return held.epoch + 1;
end
$$;

-- Begins a new copy. The one that counts stays until `finish`, unless there's no room for both.
create or replace function friday.begin_copy(
    the_epoch bigint, the_writer uuid, new_copy uuid, new_token uuid, new_key bytea, without_old boolean
) returns void
language plpgsql security definer set search_path = pg_catalog, pg_temp as $$
begin
    perform friday.expect_writer(the_epoch, the_writer);
    if exists (select from friday.copies c where c.id = new_copy) then
        return;
    end if;
    if without_old then
        update friday.owner set current = null;
        truncate friday.copies, friday.records;  -- unlike delete, it gives the room back at once
    end if;
    delete from friday.copies c where c.id is distinct from (select o.current from friday.owner o);
    insert into friday.copies (id, token, wrapped_key) values (new_copy, new_token, new_key);
end
$$;

-- Writes a batch on top of the one with `last_token`. A record without contents is deleted. Returns how
-- much the database takes up.
create or replace function friday.send(
    the_epoch bigint, the_writer uuid, the_copy uuid, last_token uuid, new_token uuid, new_number bigint,
    new_head bytea, names bytea[], contents bytea[]
) returns bigint
language plpgsql security definer set search_path = pg_catalog, pg_temp as $$
declare
    held friday.copies;
begin
    perform friday.expect_writer(the_epoch, the_writer);
    select * into held from friday.copies c where c.id = the_copy for update;
    if held.token = new_token then
        return pg_database_size(current_database());  -- it's here already
    end if;
    if held.token is distinct from last_token or held.number + 1 <> new_number then
        raise exception 'the copy isn''t as this computer left it' using errcode = 'ZF002';
    end if;
    delete from friday.records r using unnest(names, contents) as sent (name, sealed)
        where r.copy = the_copy and r.name = sent.name and sent.sealed is null;
    insert into friday.records (copy, name, number, sealed)
        select the_copy, sent.name, new_number, sent.sealed
        from unnest(names, contents) as sent (name, sealed) where sent.sealed is not null
        on conflict (copy, name) do update set number = excluded.number, sealed = excluded.sealed;
    update friday.copies c set number = new_number, token = new_token, head = new_head, sent_at = now()
        where c.id = the_copy;
    return pg_database_size(current_database());
end
$$;

-- The new copy is whole: from now on it counts, and the others go.
create or replace function friday.finish(the_epoch bigint, the_writer uuid, the_copy uuid) returns void
language plpgsql security definer set search_path = pg_catalog, pg_temp as $$
begin
    perform friday.expect_writer(the_epoch, the_writer);
    if not exists (select from friday.copies c where c.id = the_copy) then
        raise exception 'the copy isn''t as this computer left it' using errcode = 'ZF002';
    end if;
    update friday.owner set current = the_copy;
    delete from friday.copies c where c.id <> the_copy;
end
$$;

-- The records after a name, in order, up to about so many bytes.
create or replace function friday.page(the_copy uuid, after bytea, most_bytes bigint)
returns table (name bytea, number bigint, sealed bytea)
language plpgsql stable security definer set search_path = pg_catalog, pg_temp as $$
declare
    total bigint := 0;
begin
    for name, number, sealed in
        select r.name, r.number, r.sealed from friday.records r
        where r.copy = the_copy and r.name > after order by r.name
    loop
        return next;
        total := total + octet_length(sealed);
        exit when total >= most_bytes;
    end loop;
end
$$;

-- The same key, encrypted with another passphrase.
create or replace function friday.rewrap(the_epoch bigint, the_writer uuid, the_copy uuid, new_key bytea) returns void
language plpgsql security definer set search_path = pg_catalog, pg_temp as $$
begin
    perform friday.expect_writer(the_epoch, the_writer);
    update friday.copies c set wrapped_key = new_key where c.id = the_copy;
end
$$;

-- Deletes the copy.
create or replace function friday.erase(the_epoch bigint, the_writer uuid) returns void
language plpgsql security definer set search_path = pg_catalog, pg_temp as $$
begin
    perform friday.expect_writer(the_epoch, the_writer);
    update friday.owner set current = null;
    truncate friday.copies, friday.records;
end
$$;

-- Postgres lets everybody run a new function, and Supabase gives its public roles rights of their own.
-- All of that goes, and only Friday's role gets something back.
do $$
declare
    who text;
    what regprocedure;
begin
    foreach who in array array['public', 'anon', 'authenticated', 'service_role', 'friday_copy'] loop
        if who = 'public' or exists (select from pg_catalog.pg_roles where rolname = who) then
            execute format('revoke all on schema friday from %s', who);
            execute format('revoke all on all tables in schema friday from %s', who);
            execute format('revoke all on all functions in schema friday from %s', who);
        end if;
    end loop;
    grant usage on schema friday to friday_copy;
    for what in
        select p.oid from pg_catalog.pg_proc p
        where p.pronamespace = 'friday'::regnamespace and p.proname <> 'expect_writer'
    loop
        execute format('grant execute on function %s to friday_copy', what);
    end loop;
end
$$;

commit;
