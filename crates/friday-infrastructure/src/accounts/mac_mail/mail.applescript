-- Asks Apple's Mail app (docs/decisions/0046-mail-through-the-mac.md). It only reads: nothing here changes,
-- moves, deletes or sends anything in Mail, and a test checks that.
--
-- `osascript - STEP SECONDS ARGUMENTS...` reads this from its input. What the user looks for never becomes part
-- of a script: only ids, numbers and a folder's name arrive here, as arguments. The answer is JSON. A problem is
-- an error with a number, since macOS's messages can have names in them.

use framework "Foundation"
use scripting additions

on run argv
	set theStep to item 1 of argv
	set theLimit to (item 2 of argv) as integer
	-- Without this, asking would open Mail, in front of everything.
	if not (application id "com.apple.mail" is running) then error number -600
	set theEnd to (current date) + theLimit
	with timeout of theLimit seconds
		if theStep is "accounts" then
			return my toJson(my accountList())
		else if theStep is "check" then
			my foldersOf(item 3 of argv)
			return "{}"
		else if theStep is "nested" then
			return my toJson(my nestedIn(item 3 of argv))
		else if theStep is "headers" then
			return my toJson(my headersIn(item 3 of argv, (item 4 of argv) as integer, theEnd))
		else if theStep is "texts" then
			return my toJson(my textsOf(item 3 of argv, (item 4 of argv) as integer, items 5 thru -1 of argv, theEnd))
		else if theStep is "read" then
			return my toJson(my oneEmail(item 3 of argv, (item 4 of argv) as integer, (item 5 of argv) as integer, item 6 of argv))
		end if
	end timeout
	error number 1000
end run

on toJson(theValue)
	set theData to current application's NSJSONSerialization's dataWithJSONObject:theValue options:0 |error|:(missing value)
	return (current application's NSString's alloc()'s initWithData:theData encoding:4) as text
end toJson

-- "2027-01-31T09:30:00", by this computer's clock.
on written(theDate)
	return (theDate as «class isot») as string
end written

on accountList()
	set found to {}
	tell application id "com.apple.mail"
		repeat with one in (get accounts)
			if enabled of one then
				set theKind to "other"
				if account type of one is unknown then set theKind to "unknown"
				set end of found to {|id|:(id of one) as text, |name|:(name of one) as text, |kind|:theKind}
			end if
		end repeat
	end tell
	return found
end accountList

-- Error 1001: the account isn't in Mail any more.
on foldersOf(accountId)
	tell application id "com.apple.mail"
		repeat with one in (get accounts)
			if (id of one) as text is accountId then
				if not (enabled of one) then error number 1001
				return (get mailboxes of one)
			end if
		end repeat
	end tell
	error number 1001
end foldersOf

-- For `check-mail`: how many folders are inside others, and how many of those Mail also lists with the rest.
on nestedIn(accountId)
	set boxes to my foldersOf(accountId)
	set theNames to {}
	set nestedOnes to 0
	set listedOnes to 0
	tell application id "com.apple.mail"
		repeat with box in boxes
			set end of theNames to (name of box) as text
		end repeat
		repeat with box in boxes
			repeat with inner in (get mailboxes of box)
				set nestedOnes to nestedOnes + 1
				set innerName to (name of inner) as text
				repeat with oneName in theNames
					if (contents of oneName) is innerName or (contents of oneName) ends with ("/" & innerName) then
						set listedOnes to listedOnes + 1
						exit repeat
					end if
				end repeat
			end repeat
		end repeat
	end tell
	return {|nested|:nestedOnes, |listed|:listedOnes}
end nestedIn

-- The names of the folders that a search leaves out: junk, trash and drafts.
on leftOut(accountId)
	set found to {}
	tell application id "com.apple.mail"
		repeat with theGroup in {junk mailbox, trash mailbox, drafts mailbox}
			try
				repeat with box in (get mailboxes of theGroup)
					if (id of account of box) as text is accountId then set end of found to (name of box) as text
				end repeat
			on error number code
				if code is -1712 then error number code
			end try
		end repeat
	end tell
	return found
end leftOut

-- What each folder has, without the texts. Each list is one question to Mail, which is what makes it fast.
on headersIn(accountId, most, theEnd)
	set boxes to my foldersOf(accountId)
	set skipped to my leftOut(accountId)
	set found to {}
	set stoppedEarly to false
	repeat with place from 1 to count of boxes
		if (current date) ≥ theEnd then
			set stoppedEarly to true
			exit repeat
		end if
		set box to item place of boxes
		tell application id "com.apple.mail"
			set boxName to (name of box) as text
			if boxName is not in skipped then
				set steady to false
				repeat 3 times
					set total to count of messages of box
					if total is 0 then
						set steady to true
						exit repeat
					end if
					set many to total
					if many > most then set many to most
					set theIds to id of messages 1 thru many of box
					set theDates to date received of messages 1 thru many of box
					set theSenders to sender of messages 1 thru many of box
					set theSubjects to subject of messages 1 thru many of box
					set theMarks to read status of messages 1 thru many of box
					-- An email that came or went meanwhile would give others the wrong subject.
					if (count of messages of box) is total and (id of messages 1 thru many of box) is theIds then
						set steady to true
						exit repeat
					end if
				end repeat
				if not steady then
					set stoppedEarly to true
				else if total > 0 then
					set theTimes to {}
					repeat with oneDate in theDates
						set end of theTimes to my written(contents of oneDate)
					end repeat
					set end of found to {|name|:boxName, |place|:place, |total|:total, |ids|:theIds, |dates|:theTimes, |senders|:theSenders, |subjects|:theSubjects, |marks|:theMarks}
				end if
			end if
		end tell
	end repeat
	return {|folders|:found, |stopped_early|:stoppedEarly}
end headersIn

-- `wanted` has three items for each email: the place of its folder, its place there, and its id. A place can
-- be another email's by now, so the id decides.
on textsOf(accountId, most, wanted, theEnd)
	set boxes to my foldersOf(accountId)
	set found to {}
	repeat with n from 1 to (count of wanted) by 3
		if (current date) ≥ theEnd then exit repeat
		set boxPlace to (item n of wanted) as integer
		set emailPlace to (item (n + 1) of wanted) as integer
		set emailId to (item (n + 2) of wanted) as integer
		try
			set box to item boxPlace of boxes
			tell application id "com.apple.mail"
				set one to missing value
				try
					set one to message emailPlace of box
					if id of one is not emailId then set one to missing value
				end try
				if one is missing value then set one to first message of box whose id is emailId
				set end of found to {|id|:emailId, |text|:my firstPart(content of one, most), |to|:my recipientsOf(one)}
			end tell
		on error number code
			-- One that went meanwhile shouldn't hide the others.
			if code is -1712 or code is -1743 then error number code
		end try
	end repeat
	return found
end textsOf

-- Looks in the folder with that name first, and then in the others: it may have been moved. Error 1002: it's gone.
on oneEmail(accountId, most, emailId, boxName)
	set boxes to my foldersOf(accountId)
	repeat with isNamed in {true, false}
		repeat with box in boxes
			tell application id "com.apple.mail"
				if (((name of box) as text) is boxName) is (contents of isNamed) then
					set found to (messages of box whose id is emailId)
					if (count of found) > 0 then
						set one to item 1 of found
						return {|id|:emailId, |from|:sender of one, |to|:my recipientsOf(one), |subject|:subject of one, |date|:my written(date received of one), |is_read|:read status of one, |text|:my firstPart(content of one, most), |attachments|:count of mail attachments of one}
					end if
				end if
			end tell
		end repeat
	end repeat
	error number 1002
end oneEmail

on recipientsOf(one)
	try
		tell application id "com.apple.mail" to set found to address of to recipients of one
		set AppleScript's text item delimiters to ", "
		set joined to found as text
		set AppleScript's text item delimiters to ""
		return joined
	on error number code
		set AppleScript's text item delimiters to ""
		if code is -1712 then error number code
		return ""
	end try
end recipientsOf

on firstPart(theContent, most)
	if theContent is missing value then return ""
	set theText to theContent as text
	if (length of theText) > most then return text 1 thru most of theText
	return theText
end firstPart
