// Copy to Assets in YOUR private/Build & Test VRChat Worlds SDK (UdonSharp) project.
// Local interaction only; no synchronization, remote player reads, name/ID, network or file access.
using System.Globalization;
using UdonSharp;
using UnityEngine;
using VRC.SDKBase;
using UnityEngine.UI;

[UdonBehaviourSyncMode(BehaviourSyncMode.None)]
public class VRFusionAvatarCapture : UdonSharpBehaviour
{
    public Text output; // Optional in-world Text field. The profile also appears in local debug output.
    private bool pending;
    public override void Interact() {
        if (pending) return;
        pending=true;
        if(output!=null) output.text="Stand upright with arms horizontal. Capturing in 4 seconds…";
        SendCustomEventDelayedSeconds(nameof(Capture),4f);
    }
    public void Capture() {
        if(!pending) return;
        pending=false;
        VRCPlayerApi player=Networking.LocalPlayer;
        if(!Utilities.IsValid(player)) return;
        HumanBodyBones[] bones = { HumanBodyBones.Hips, HumanBodyBones.Chest, HumanBodyBones.Head,
            HumanBodyBones.LeftUpperArm, HumanBodyBones.RightUpperArm, HumanBodyBones.LeftLowerArm, HumanBodyBones.RightLowerArm,
            HumanBodyBones.LeftUpperLeg, HumanBodyBones.RightUpperLeg, HumanBodyBones.LeftLowerLeg, HumanBodyBones.RightLowerLeg,
            HumanBodyBones.LeftFoot, HumanBodyBones.RightFoot, HumanBodyBones.LeftToes, HumanBodyBones.RightToes };
        Vector3[] b=new Vector3[15];
        for(int i=0;i<bones.Length;i++) {
            b[i]=player.GetBonePosition(bones[i]);
            if(i<13 && b[i]==Vector3.zero) { if(output!=null) output.text="Required bone missing; move away from world origin and retry."; return; }
        }
        string code=BuildCode(b,b[13]!=Vector3.zero,b[14]!=Vector3.zero);
        if(code.Length==0) { if(output!=null) output.text="Invalid pose/geometry. Straight legs, horizontal arms; retry."; return; }
        if(output!=null) output.text=code;
        Debug.Log(code); // local, single user-triggered marker; no identity or world coordinates
    }
    private string BuildCode(Vector3[] b,bool leftToePresent,bool rightToePresent) {
        Vector3 hip = b[0], chest = b[1], head = b[2];
        Vector3 leftShoulder = b[3], rightShoulder = b[4];
        Vector3 leftElbow = b[5], rightElbow = b[6];
        Vector3 leftHip = b[7], rightHip = b[8], leftKnee = b[9], rightKnee = b[10];
        Vector3 leftFoot = b[11], rightFoot = b[12], leftToe = b[13], rightToe = b[14];
        if (!leftToePresent) leftToe = leftFoot;
        if (!rightToePresent) rightToe = rightFoot;
        float ground = Mathf.Min(Mathf.Min(leftFoot.y, rightFoot.y), Mathf.Min(leftToe.y, rightToe.y));
        float height = head.y-ground;
        Vector3 lateral = rightShoulder-leftShoulder; lateral.y = 0f;
        float width = lateral.magnitude;
        if (!(height>0.15f && height<10f) || !(width/height>0.06f && width/height<0.7f)) return "";
        lateral /= width;
        if (Mathf.Abs(leftElbow.y-leftShoulder.y)>0.12f*height || Mathf.Abs(rightElbow.y-rightShoulder.y)>0.12f*height ||
            Vector3.Dot(leftElbow-leftShoulder,lateral)>-0.06f*height || Vector3.Dot(rightElbow-rightShoulder,lateral)<0.06f*height ||
            leftHip.y-leftKnee.y<0.08f*height || rightHip.y-rightKnee.y<0.08f*height ||
            leftKnee.y-leftFoot.y<0.08f*height || rightKnee.y-rightFoot.y<0.08f*height ||
            (leftHip.y-leftKnee.y)<0.75f*Vector3.Distance(leftHip,leftKnee) ||
            (rightHip.y-rightKnee.y)<0.75f*Vector3.Distance(rightHip,rightKnee) ||
            (leftKnee.y-leftFoot.y)<0.75f*Vector3.Distance(leftKnee,leftFoot) ||
            (rightKnee.y-rightFoot.y)<0.75f*Vector3.Distance(rightKnee,rightFoot)) return "";
        Vector3[] anchors = new Vector3[8];
        anchors[0] = hip;
        anchors[1] = Vector3.Lerp(chest, (leftShoulder+rightShoulder)*0.5f, 0.35f);
        anchors[2] = Vector3.Lerp(leftToe,leftFoot,0.5f); anchors[3] = Vector3.Lerp(rightToe,rightFoot,0.5f);
        anchors[4] = Vector3.Lerp(leftKnee,leftHip,0.25f); anchors[5] = Vector3.Lerp(rightKnee,rightHip,0.25f);
        anchors[6] = Vector3.Lerp(leftElbow,leftShoulder,0.5f); anchors[7] = Vector3.Lerp(rightElbow,rightShoulder,0.5f);
        string code = "VRFAV1:";
        for (int i=0;i<8;i++) {
            float x=Vector3.Dot(anchors[i]-hip,lateral)/height, y=(anchors[i].y-ground)/height;
            if (!(x>=-1f && x<=1f && y>=-0.1f && y<=1.2f)) return "";
            if (i>0) code += ",";
            code += Mathf.RoundToInt(x*1000f).ToString(CultureInfo.InvariantCulture)+","+Mathf.RoundToInt(y*1000f).ToString(CultureInfo.InvariantCulture);
        }
        return code;
    }
}
