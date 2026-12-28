# Settings Mapper

Settings Mapper is a program for macOS and Windows that finds where your Fujifilm camera keeps each custom setting in its settings backup file. You don't need to install anything else or use the command line. It talks to the camera over USB, saves what it finds on your computer, and you send the results to the project to add to the record.

It works on a Mac with macOS 11 or later and on a 64-bit PC with Windows 10 or 11. It doesn't run on Linux.

> Settings Mapper has no release yet: there's no download, and a program built from source has no address to send results to. To try it now, build it as [the tools guide](../README.md#desktop-mapper) describes. The rest of this page describes a released program.

## What it does to your camera

The program does three jobs. Each one starts from its own card on the first page.

- **Survey.** Reads the settings file three times. It changes nothing on the camera and takes under a minute. It works on any Fujifilm camera.
- **Map.** Changes one custom settings bank's settings, one at a time, and reads the file after each change. A map makes about 220 changes and takes about a minute. It saves a copy of the bank before the first change and puts every setting back at the end.
- **ISO by hand.** ISO isn't a setting the program can change, so you set it on the camera and save it into the bank yourself, once for each of 30 values. You unplug and replug the camera for each value, and you can stop whenever you like.

If a map stops partway, for example because the cable comes out, open the program again. It offers to put the bank back from the copy it saved.

The record holds maps of an X-T50 and an X-E5. Before it maps any other camera, the program warns that the camera may answer in ways it hasn't seen. It refuses the X-T20, X-T3, X-T30, and X-Pro3, where the record finds no way to change a bank over USB. It also refuses a camera that reports no serial number: after a map that stopped, the program couldn't tell that it's the same camera, so it couldn't put the bank back.

Connecting third-party software to a Fujifilm camera might void its warranty. Before you start, read the [warranty note](../../README.md#warranty).

## Download and open it

Download the program for your computer from the project's Releases page, once a release is published there.

### Mac

1. Unzip the file whose name ends in `macOS.zip`, and drag **Settings Mapper** to Applications.
2. Open it. If macOS says it can't check the app for malicious software, click **Done**, open **System Settings › Privacy & Security**, scroll down, and click **Open Anyway** next to Settings Mapper. Then open it again.
3. Before you plug in the camera, quit Photos, Image Capture, and X RAW Studio.

### Windows

1. Open the file whose name ends in `Windows.exe`.
2. If Windows shows "Windows protected your PC", click **More info**, then **Run anyway**.
3. Before you plug in the camera, close X RAW Studio and the Photos app, and dismiss any AutoPlay prompt.

## Run it

The program walks you through each job. Before a map it asks you to set these on the camera:

- **USB connection setting** to **USB RAW CONV./BACKUP RESTORE**. The menu wording varies slightly between cameras.
- **AUTO POWER OFF** to **OFF**, because a camera that switches itself off ends the map partway.
- The bank's ISO to the value the program names, or higher. Below it, some cameras refuse some Dynamic Range values, and the map can't see where they go.
- The bank you chose as the custom setting the camera shoots with, and the Film Simulation dial at **C** on a camera that has one. Leave both until the map finishes.
- **AUTO UPDATE CUSTOM SETTING** to **DISABLE**, on a camera that has it.

The map measures black-and-white toning in the bank alone first, one write at a time. Only if the camera refuses that write, and only with AUTO UPDATE CUSTOM SETTING reported off, it tries once more: for a few seconds it changes a film simulation setting the camera keeps outside its banks, and puts it back before it goes on. With AUTO UPDATE CUSTOM SETTING on, or when you're not sure, the map leaves that setting alone. The results say which of the two the camera took, for each of the two toning settings.

When a job finishes, the program names the folder its results are in, inside `settings-mapper-runs` in your Documents folder.

## Send your results

When a job finishes, its last page has a card for emailing the results:

1. Click **Make the zip to send**. The program puts the run's folder into one .zip file and opens Finder or File Explorer with the zip selected.
2. Click **Copy the address**, start an email to it in whatever email app or webmail you use, and drag the zip into the email. A program built from source has no address and tells you to ask whoever gave it to you.

The zip leaves out your camera's serial number, every part of its settings file the run didn't change, and the settings of every bank but the one mapped, but it's meant only for the project: email it rather than posting it anywhere public, such as a GitHub issue. If the program stops unexpectedly, it shows a message instead: email a picture of that message to the same address.

## What the results hold, and what stays on your computer

The results hold the parts of the camera's settings file the run changed, and the start of the file, which names the model. Everything else is written as zeros: your camera's serial number, any names and text the camera keeps, and the settings the run didn't change. Where the map writes its test names over a bank's name, the results hold other characters in place of the name you gave the bank. The run names your camera only by a code made from its serial number with a key that stays on your computer, so nobody else can work out the serial from it.

A map's results also hold a record of everything the program asked the camera and what the camera answered. Before a map changes anything it reads the settings of every custom settings bank. The record keeps those of the bank being mapped and leaves out every other bank's, along with the names you gave your banks. It also keeps the film simulation setting the camera holds outside its banks.

Because of this, the results show none of the settings file beyond its start and what a run changed, and of your banks' settings only those of the bank a map mapped, apart from its ISO and name. If the project needs more of the file, it has to ask you for another run.

Some things stay on your computer and are never in the results, in a folder named **Settings Mapper**: in your user's **Library › Application Support** folder on a Mac, and in **AppData\Local** on Windows. It holds the key for the camera's code, a copy of each map's first settings file, the copy of each bank a map saved before its first change, and the film simulation setting the camera kept outside its banks before a map, until the map or a restore has read it back. The program uses them to put a bank back after a map stops and to check that it's the same camera. Deleting the folder removes them all; after that, the program can no longer put back a map that stopped, and gives the same camera a different code.
